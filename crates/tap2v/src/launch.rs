mod platform;
mod ui;

use anyhow::{Context as _, Result};
use gpui::{prelude::*, *};
use std::{env, path::PathBuf};
use tap2v_core::Library;

fn run() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    #[cfg(all(feature = "qa", target_os = "android"))]
    let args = ui::bench::android_args(args);
    #[cfg(not(feature = "qa"))]
    anyhow::ensure!(
        !args
            .iter()
            .any(|s| matches!(s.as_str(), "--benchmark-ui" | "--exercise-ui")),
        "rebuild with --features qa to run UI tests"
    );
    let demo = args.iter().any(|x| {
        x == "--demo" || x == "--smoke-ui" || x == "--benchmark-ui" || x == "--exercise-ui"
    });
    #[cfg(target_os = "windows")]
    if !demo && platform::forward(&args) {
        return Ok(());
    }
    let temporary = demo || (cfg!(target_os = "macos") && args.iter().any(|x| x == "--mac-smoke"));
    let root = if temporary {
        #[cfg(all(feature = "qa", target_os = "android"))]
        let base = PathBuf::from(platform::invoke::<String>(
            "qa-home",
            &serde_json::json!({}),
        )?);
        #[cfg(not(all(feature = "qa", target_os = "android")))]
        let base = env::temp_dir();
        base.join(format!("tap2v-{}", tap2v_core::random_id()?))
    } else if let Some(path) = env::var_os("TAP2V_HOME") {
        PathBuf::from(path)
    } else if platform::MOBILE {
        platform::mobile_home()?
    } else if cfg!(target_os = "windows") {
        PathBuf::from(env::var_os("LOCALAPPDATA").context("LOCALAPPDATA")?).join("Tap2V")
    } else {
        PathBuf::from(env::var_os("HOME").context("HOME")?)
            .join("Library/Application Support/Tap2V")
    };
    #[cfg(target_os = "macos")]
    if args.first().is_some_and(|arg| arg == "--recovery-monitor") {
        return platform::recovery::monitor(&root, &args);
    }
    if temporary {
        std::fs::create_dir(&root)?;
    }
    let (mut db, loading) = if temporary {
        (Library::open(&root)?, false)
    } else {
        Library::open_panel(&root)?
    };
    if demo && !(platform::MOBILE && args.iter().any(|a| a == "--benchmark-ui")) {
        ui::samples(&mut db)?;
    }
    #[cfg(feature = "qa")]
    if !platform::MOBILE && args.iter().any(|a| a == "--benchmark-ui") {
        ui::bench::seed(&mut db)?;
    }
    for s in args
        .iter()
        .filter(|s| tap2v_core::item_from_link(s).is_some())
    {
        platform::post(s.to_string());
    }
    #[cfg(not(target_os = "android"))]
    let application = gpui_platform::application();
    // On macOS gpui-fast maps this request to the accessory activation
    // policy before AppKit starts. The window-capable platform is retained.
    #[cfg(target_os = "macos")]
    let application = application.with_windowing(WindowingRequest::Headless);
    #[cfg(target_os = "android")]
    let application = Application::with_platform(backend::platform());
    application.on_open_urls(|urls| {
        for s in urls {
            if tap2v_core::item_from_link(&s).is_some() {
                platform::post(s);
            }
        }
    });
    application.on_reopen(|_| platform::post("show"));
    let failure = std::rc::Rc::new(std::cell::Cell::new(false));
    let open_failed = failure.clone();
    let launch = move |cx: &mut App| {
        #[cfg(target_os = "macos")]
        if !temporary {
            platform::recovery::start(db.dir());
            cx.on_app_quit(|_| {
                platform::recovery::finish();
                std::future::ready(())
            })
            .detach();
        }
        // AppKit can terminate the process without returning from application.run().
        // Keep cleanup bound to this randomly created profile, never TAP2V_HOME.
        if temporary {
            let path = db.dir().to_owned();
            cx.on_app_quit(move |_| {
                let _ = std::fs::remove_dir_all(&path);
                std::future::ready(())
            })
            .detach();
        }
        #[cfg(target_os = "macos")]
        if args.iter().any(|v| v == "--mac-smoke") {
            if let Err(e) = platform::smoke().and_then(|_| platform::recovery::smoke(db.dir())) {
                eprintln!("{e:#}");
                let _ = std::fs::remove_dir_all(db.dir());
                std::process::exit(1)
            }
            println!("private pasteboard smoke passed");
            cx.quit();
            return;
        }
        if !platform::MOBILE {
            cx.set_activation_policy(ActivationPolicy::Accessory);
        }
        #[cfg(target_os = "macos")]
        let background = args.iter().any(|s| s == "--background");
        let opts = WindowOptions {
            window_bounds: (!platform::MOBILE)
                .then(|| main_window_bounds(&args, size(px(818.), px(542.)), cx)),
            window_min_size: (!platform::MOBILE).then_some(size(px(360.), px(336.))),
            titlebar: None,
            #[cfg(target_os = "macos")]
            show: !background,
            #[cfg(target_os = "macos")]
            focus: !background,
            kind: if cfg!(target_os = "macos") {
                WindowKind::PopUp
            } else {
                WindowKind::Normal
            },
            window_background: WindowBackgroundAppearance::Transparent,
            // An accessory popup can be visible while the paste destination
            // retains app focus. The default inactive cap alone costs 33 ms.
            // Keep demand-driven drawing and the system power/thermal limits.
            #[cfg(target_os = "macos")]
            inactive_frame_interval: None,
            is_resizable: true,
            is_minimizable: false,
            ..Default::default()
        };
        let opening = cx.open_window(opts, move |w, cx| {
            w.set_window_title("Tap2V");
            w.on_window_should_close(cx, |_, _| {
                platform::post("hide");
                false
            });
            cx.new(|cx| ui::Panel::new(db, demo, loading, &args, w, cx))
        });
        cx.spawn(async move |cx| {
            if let Err(e) = opening.await {
                open_failed.set(true);
                eprintln!("Tap2V window: {e:#}");
                cx.update(|cx| cx.quit());
            }
        })
        .detach();
    };
    #[cfg(target_os = "android")]
    backend::retain(application.run_embedded(launch));
    #[cfg(not(target_os = "android"))]
    application.run(launch);
    #[cfg(not(target_os = "android"))]
    if temporary {
        let _ = std::fs::remove_dir_all(root);
    }
    anyhow::ensure!(!failure.get(), "window initialization failed");
    #[cfg(all(feature = "qa", not(target_os = "android")))]
    anyhow::ensure!(
        !env::args().any(|s| s == "--benchmark-ui") || ui::bench::complete(),
        "incomplete UI measurements"
    );
    Ok(())
}

fn main_window_bounds(_args: &[String], size: Size<Pixels>, cx: &App) -> WindowBounds {
    // A centered half-point rect may grow by one pixel when AppKit aligns it.
    // Keep hidden texture tests independent of the height of the menu bar.
    #[cfg(all(target_os = "macos", feature = "metal-qa"))]
    if _args.iter().any(|s| s == "--background")
        && _args.iter().any(|s| s == "--smoke-ui")
        && env::var_os("TAP2V_QA_SCREEN").is_some()
    {
        return WindowBounds::Windowed(bounds(point(px(32.), px(48.)), size));
    }
    WindowBounds::centered(None, size, cx)
}
