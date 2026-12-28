"""Select only the App Group and iCloud Documents access used by Tap2V."""
from datetime import datetime, timezone

GROUPS = "com.apple.security.application-groups"
TEAM = "com.apple.developer.team-identifier"
CONTAINERS = ("com.apple.developer.icloud-container-identifiers",
              "com.apple.developer.ubiquity-container-identifiers")
SERVICES = "com.apple.developer.icloud-services"
CLOUD = "iCloud.app.tap2v"


def documents(grants):
    """Keep the single container shared with the Mac build, never the whole allowlist."""
    if not all(isinstance(grants.get(k), list) for k in (*CONTAINERS, SERVICES)):
        return {}
    if not any(CLOUD in grants[k] for k in CONTAINERS):
        return {}
    for key in CONTAINERS:
        if not any(value == CLOUD or value in ("*", "iCloud.*") for value in grants[key]):
            return {}
    if "CloudDocuments" not in grants[SERVICES] and "*" not in grants[SERVICES]:
        return {}
    return {SERVICES: ["CloudDocuments"], **{k: [CLOUD] for k in CONTAINERS}}


def ios_entitlements(profile, bundle, group, main, expected_team=None):
    expires = profile.get("ExpirationDate")
    if not isinstance(expires, datetime):
        raise ValueError("Profile has no expiration date")
    if expires.tzinfo is None:
        expires = expires.replace(tzinfo=timezone.utc)
    if expires <= datetime.now(timezone.utc):
        raise ValueError("Profile has expired")
    auth = profile["Entitlements"]
    app_id = auth.get("application-identifier")
    prefix, _, identifier = app_id.partition(".") if isinstance(app_id, str) else ("", "", "")
    if not prefix or identifier != bundle or prefix not in profile.get("ApplicationIdentifierPrefix", []):
        raise ValueError("Profile does not match this bundle identifier")
    team = auth.get(TEAM)
    if (not team or team not in profile.get("TeamIdentifier", [])
            or expected_team is not None and team != expected_team):
        raise ValueError("Application and extension profiles must share the same team")
    if (not isinstance(auth.get(GROUPS), list) or group not in auth[GROUPS]
            or not group.startswith("group.") or "*" in group):
        raise ValueError("Profile lacks the selected App Group")
    claims = {GROUPS: [group], "application-identifier": app_id, TEAM: team}
    if "get-task-allow" in auth:
        claims["get-task-allow"] = auth["get-task-allow"]
    if main:
        claims.update(documents(auth))
    return claims
