#!/usr/bin/env python3
"""Build device or simulator app + share & keyboard extensions in one bundle."""
import hashlib
import os
from pathlib import Path
import plistlib
import shutil
import subprocess as sp
import sys
import tempfile
from apple_profiles import GROUPS, SERVICES, TEAM, ios_entitlements

os.chdir(Path(__file__).resolve().parents[1])
variant = sys.argv[1] if len(sys.argv)>1 else "simulator"
if variant not in ["simulator", "device"]:
    sys.exit("package-ios.py [simulator|device]")
device = variant == "device"
arch = "aarch64-apple-ios" + ("" if device else "-sim")
os_target = "arm64-apple-ios17.6" + ("" if device else "-simulator")
sdk = "iphoneos" if device else "iphonesimulator"
platform = "iPhoneOS" if device else "iPhoneSimulator"
identifier = os.environ.get("TAP2V_IOS_BUNDLE", "app.tap2v")
group = os.environ.get("TAP2V_GROUP", "group.app.tap2v.shared")
profile_dir = os.environ.get("TAP2V_IOS_PROFILES")
identity = os.environ.get("TAP2V_IOS_IDENTITY", "-") if device else "-"
if device and bool(profile_dir) != (identity != "-"):
    sys.exit("Provide both TAP2V_IOS_PROFILES and TAP2V_IOS_IDENTITY")
out = Path("dist")/("ios-"+variant+"-arm64")
qa = not device and os.environ.get("TAP2V_IOS_QA") == "1"
if qa:
    out=Path("dist/ios-simulator-qa-arm64")
out.mkdir(parents=True, exist_ok=True)

def run(*args):
    sp.run(args,check=True)

def info(name, kind):
    d = {"CFBundleDisplayName":"Tap2V","CFBundleName":name,
         "CFBundleExecutable":name, "CFBundlePackageType":kind,
         "CFBundleIdentifier": identifier+("." + name.lower() if kind=="XPC!" else ""),
         "CFBundleDevelopmentRegion":"zh-Hans","CFBundleLocalizations":["zh-Hans","en"],
         "CFBundleVersion":"1","CFBundleShortVersionString":"0.1.0","CFBundleInfoDictionaryVersion":"6.0",
         "CFBundleSupportedPlatforms":[platform],"LSRequiresIPhoneOS":True,
         "MinimumOSVersion":"17.6","UIDeviceFamily":[1,2],"Tap2VGroup":group}
    if name == "Tap2V":
        icon = {"CFBundlePrimaryIcon":{"CFBundleIconFiles":["icon_60x60","icon_76x76"]}}
        d.update(CFBundleIcons=icon,UILaunchScreen={},UISupportsDocumentBrowser=False,
                 CADisableMinimumFrameDurationOnPhone=True,
                 UIApplicationSceneManifest={"UIApplicationSupportsMultipleScenes":False,"UISceneConfigurations":{}},
                 NSLocalNetworkUsageDescription="Tap2V syncs your clipboard history with paired devices on your local network.",
                 CFBundleURLTypes=[{"CFBundleURLName":identifier,"CFBundleURLSchemes":["tap2v"]}])
        d["CFBundleIcons~ipad"]=icon
    else:
        ext = {"NSExtensionPrincipalClass":"Tap"+name}
        d["NSExtension"]=ext
        if name=="Share":
            rule={"NSExtensionActivationSupportsText":True,
                  "NSExtensionActivationSupportsWebURLWithMaxCount":32,
                  "NSExtensionActivationSupportsFileWithMaxCount":32,
                  "NSExtensionActivationSupportsImageWithMaxCount":32}
            ext.update(NSExtensionPointIdentifier="com.apple.share-services",
                       NSExtensionAttributes={"NSExtensionActivationRule":rule})
        else:
            ext.update(NSExtensionPointIdentifier="com.apple.keyboard-service",
                       NSExtensionAttributes={"IsASCIICapable":False,"PrefersRightToLeft":False,
                                              "PrimaryLanguage":"zh-Hans","RequestsOpenAccess":False})
    return d

profiles = {}
if device and profile_dir:
    team = None
    for name in ("Tap2V", "Share", "Keyboard"):
        profile = Path(profile_dir) / (name + ".mobileprovision")
        payload = plistlib.loads(sp.check_output(["security", "cms", "-D", "-i", profile]))
        app = name == "Tap2V"
        bundle = info(name, "APPL" if app else "XPC!")["CFBundleIdentifier"]
        try:
            claims = ios_entitlements(payload, bundle, group, app, team)
        except ValueError as error:
            sys.exit(f"{name}: {error}")
        team = claims[TEAM]
        if app and SERVICES not in claims:
            print("Profile does not authorize Tap2V iCloud Documents. Cloud sync will be unavailable.",
                  file=sys.stderr)
        profiles[name] = (profile, claims)


def sign(path,name,kind):
    d=info(name,kind)
    (path/"Info.plist").write_bytes(plistlib.dumps(d,fmt=plistlib.FMT_BINARY))
    if name == "Tap2V":
        for lang,description in [
            ("en", d["NSLocalNetworkUsageDescription"]),
            ("zh-Hans","Tap2V 通过局域网与您配对的设备同步剪贴板历史。"),
        ]:
            loc=path/(lang+".lproj")
            loc.mkdir(exist_ok=True)
            (loc/"InfoPlist.strings").write_bytes(plistlib.dumps(
                {"NSLocalNetworkUsageDescription":description},fmt=plistlib.FMT_BINARY))
    ent={GROUPS:[group]}
    if name in profiles:
        profile, ent = profiles[name]
        shutil.copyfile(profile,path/"embedded.mobileprovision")
    ent_path=path.parent.parent/(name+".entitlements") if kind=="APPL" else path.parents[3]/(name+".entitlements")
    ent_path.write_bytes(plistlib.dumps(ent))
    run("codesign","--force","--sign",identity,"--entitlements",ent_path,"--generate-entitlement-der",path)
    run("codesign","--verify","--strict",path)

def simulator_entitlements(name):
    # Match Xcode's simulator link step. CoreSimulator reads entitlements
    # from the Mach-O __TEXT sections, independent of the code signature.
    if device:
        return []
    bundle = identifier + ("" if name == "Tap2V" else "." + name.lower())
    data = plistlib.dumps({"application-identifier": "FAKETEAMID." + bundle,
                           "com.apple.security.application-groups": [group]})
    directory = Path("target/ios-sim-entitlements").resolve() / hashlib.sha256(data).hexdigest()
    directory.mkdir(parents=True, exist_ok=True)
    xml = directory / "simulated.xcent"
    der = directory / "simulated.xcent.der"
    if not xml.exists() or xml.read_bytes() != data:
        xml.write_bytes(data)
    if not der.is_file() or der.stat().st_mtime_ns < xml.stat().st_mtime_ns:
        run("xcrun", "derq", "query", "--raw", "-f", "xml", "-i", xml, "-o", der)
    if name == "Tap2V":
        os.environ["TAP2V_SIM_ENTITLEMENTS"] = str(directory)
    return [f"-Wl,-sectcreate,__TEXT,__entitlements,{xml}", f"-Wl,-sectcreate,__TEXT,__ents_der,{der}"]


simulator_entitlements("Tap2V")
run(sys.executable,"scripts/release-build.py","--locked","--profile","mobile","--target",arch,"-p","tap2v","-p","tap2v-extensions",*(["--features","tap2v/qa"] if qa else []))
artifacts=Path("target")/arch/"mobile"
with tempfile.TemporaryDirectory(prefix="tap2v-ios-",dir="target") as work:
    stage=Path(work)
    app=stage/"Payload"/"Tap2V.app"
    app.mkdir(parents=True)
    shutil.copy2(artifacts/"tap2v",app/"Tap2V")
    run("xcrun","strip","-x",app/"Tap2V")
    run("xcrun","swift","packaging/macos/Icon.swift",app,"--ios")
    for name in ("Share","Keyboard"):
        ext=app/"PlugIns"/(name+".appex")
        ext.mkdir(parents=True)
        run("xcrun","--sdk",sdk,"clang","-target",os_target,"-Os","-fobjc-arc","-fblocks","-fapplication-extension",
            "-Icrates/tap2v/native","-Wl,-e,_NSExtensionMain","-Wl,-dead_strip","-framework","UIKit",
            "-framework","Foundation","-framework","CoreGraphics","-framework","UniformTypeIdentifiers",
            "-framework","Security","-lsqlite3","-lc++","-liconv","-lz",
            *simulator_entitlements(name), "packaging/ios/"+name+".m",artifacts/"libtap2v_extensions.a","-o",ext/name)
        run("xcrun","strip","-x",ext/name)
        sign(ext,name,"XPC!")
    sign(app,"Tap2V","APPL")
    run("codesign","--verify","--deep","--strict",app)
    archive=out/("Tap2V-simulator.zip" if not device else ("Tap2V.ipa" if profile_dir else "Tap2V-unprovisioned.ipa"))
    run("ditto","-c","-k","--norsrc","--keepParent",app.parent if device else app,stage/archive.name)
    shutil.copyfile(stage/archive.name,archive)
    if (out/"Tap2V.app").is_dir():shutil.rmtree(out/"Tap2V.app")
    shutil.move(app,out/"Tap2V.app")
    run(sys.executable,"scripts/measure.py",out/"Tap2V.app",archive,out/"size.json")
if device and identity=="-":print("Device artifact has no Apple provisioning profile and cannot be installed on a device.")
