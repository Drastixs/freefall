//! Manual end-to-end probe of the Hyprland backends on a real Omarchy
//! desktop, through the public API the daemon uses. Never run in CI.
//!
//! ```text
//! hypr_probe info
//! hypr_probe grab OUT.jpg [NAME|pid:N]          full screen, or Private mode
//! hypr_probe ax NAME|pid:N                      the target's element table
//! hypr_probe input STEP...                      drive mode, full screen
//!     (FF_PRIVATE=NAME|pid:N: Private mode, with its target checks)
//!     move X Y | click X Y | rclick X Y | here (click, no move) |
//!     scroll X Y DY | type TEXT | press KEY+KEY | hold KEY | release |
//!     held | sleep MS
//! hypr_probe watch SECONDS [X Y]                takeover events; with X Y the
//!                                               agent moves there first
//! ```

use std::time::{Duration, Instant};

use freefall_client_core::lines::Button;
use freefall_client_core::plan::PlannedEvent;
use freefall_client_core::privacy::{CaptureScope, element_table, plan_capture};
use freefall_client_core::protocol::Mode;
use freefall_linux::{Options, hypr, hyprland_backends, hyprland_backends_with};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Err(e) = run(&args) {
        eprintln!("error: {e}");
        std::process::exit(1);
    }
}

fn run(args: &[String]) -> Result<(), String> {
    match args.first().map(String::as_str) {
        Some("info") => {
            for m in hypr::monitors()? {
                println!(
                    "monitor {} {}x{} scale {} at {},{} logical {:?} workspace {}",
                    m.name,
                    m.width,
                    m.height,
                    m.scale,
                    m.x,
                    m.y,
                    m.logical(),
                    m.active_workspace.id
                );
            }
            let m = hypr::monitors()?;
            for c in hypr::clients()? {
                println!(
                    "client pid {} class {} title {:?} rect {:?} ws {} floating {} focus {} shown {}",
                    c.pid,
                    c.class,
                    c.title,
                    c.rect(),
                    c.workspace.id,
                    c.floating,
                    c.focus_history_id,
                    c.shown(&m)
                );
            }
            println!("cursor {:?}", hypr::cursor_pos()?);
            Ok(())
        }
        Some("grab") => {
            let out = args.get(1).ok_or("grab OUT.jpg [NAME]")?;
            let private = args.get(2).map(String::as_str);
            let options = Options {
                shown_layers: vec!["freefall-overlay".into()],
            };
            let mut real = hyprland_backends_with(Mode::DryRun, private, &options)?;
            let cap = &mut real.backends.capture;
            cap.refresh();
            println!("displays {:?}", cap.displays());
            let bounds = cap.display_bounds(1).ok_or("no display 1")?;
            let scope = match (private, real.target) {
                (Some(name), Some(binding)) => CaptureScope::Private {
                    display: 1,
                    binding,
                    name: name.into(),
                },
                _ => CaptureScope::FullScreen { display: 1 },
            };
            let windows = cap.windows();
            println!("target {:?}", real.target);
            let plan = plan_capture(&scope, bounds, &windows).map_err(|e| format!("{e:?}"))?;
            println!("plan {plan:?}");
            let f = cap.grab(1, &plan)?;
            println!(
                "frame {}x{} owner {:?} jpeg {} bytes",
                f.width,
                f.height,
                f.owner,
                f.jpeg.len()
            );
            std::fs::write(out, &f.jpeg).map_err(|e| e.to_string())
        }
        Some("ax") => {
            let name = args.get(1).ok_or("ax NAME")?;
            let mut real = hyprland_backends(Mode::DryRun, Some(name))?;
            let target = real.target.ok_or("no target")?;
            let bounds = real.backends.capture.display_bounds(1).ok_or("no display")?;
            let frame = [bounds[2] as u32, bounds[3] as u32];
            let tree = real.backends.ax.tree(target, bounds, frame)?;
            if std::env::var("FF_TREE").is_ok() {
                fn show(n: &freefall_client_core::privacy::AxNode, d: usize) {
                    println!(
                        "{}{} {:?} secure {} enabled {} rect {:?}",
                        "  ".repeat(d),
                        n.role,
                        n.title,
                        n.secure,
                        n.enabled,
                        n.rect
                    );
                    for c in &n.children {
                        show(c, d + 1);
                    }
                }
                tree.iter().for_each(|n| show(n, 0));
            }
            let (table, _) = element_table(&tree, target, frame);
            for e in table {
                println!(
                    "#{:?} {} {:?} label {:?} value {:?} at [{}, {}, {}, {}]",
                    e.n, e.role, e.title, e.label, e.value, e.x, e.y, e.w, e.h
                );
            }
            Ok(())
        }
        Some("atspi-raw") => {
            use freefall_linux::atspi::{ObjRef, Source};
            let pid: u32 = args.get(1).ok_or("atspi-raw PID")?.parse().map_err(|_| "pid")?;
            let mut src = freefall_linux::atspi_dbus::DbusSource::connect()?;
            fn walk(src: &mut freefall_linux::atspi_dbus::DbusSource, o: &ObjRef, d: usize) {
                if d > 8 {
                    return;
                }
                match src.info(o) {
                    Ok(i) => println!(
                        "{}role {} {:?} name {:?} extents {:?}",
                        "  ".repeat(d),
                        i.role,
                        i.role_name,
                        i.name,
                        i.extents
                    ),
                    Err(e) => println!("{}error {e}", "  ".repeat(d)),
                }
                for c in src.children(o).unwrap_or_default() {
                    walk(src, &c, d + 1);
                }
            }
            for app in src.apps()? {
                if src.pid(&app.bus) == Some(pid) {
                    walk(&mut src, &app, 0);
                }
            }
            Ok(())
        }
        Some("input") => {
            let private = std::env::var("FF_PRIVATE").ok().filter(|s| !s.is_empty());
            let mut real = hyprland_backends(Mode::Drive, private.as_deref())?;
            let target = real.target;
            println!("target {target:?}");
            let input = &mut real.backends.input;
            println!("input backend {}", input.name());
            let mut it = args[1..].iter();
            let num = |s: Option<&String>| -> Result<f64, String> {
                s.ok_or("missing number")?.parse().map_err(|_| "bad number".to_string())
            };
            while let Some(step) = it.next() {
                let events = match step.as_str() {
                    "move" => vec![PlannedEvent::MouseMove {
                        x: num(it.next())?,
                        y: num(it.next())?,
                    }],
                    "click" | "rclick" => {
                        let button = if step == "click" { Button::Left } else { Button::Right };
                        vec![
                            PlannedEvent::MouseMove {
                                x: num(it.next())?,
                                y: num(it.next())?,
                            },
                            PlannedEvent::MouseDown { button },
                            PlannedEvent::MouseUp { button },
                        ]
                    }
                    "here" => vec![
                        PlannedEvent::MouseDown { button: Button::Left },
                        PlannedEvent::MouseUp { button: Button::Left },
                    ],
                    "scroll" => vec![
                        PlannedEvent::MouseMove {
                            x: num(it.next())?,
                            y: num(it.next())?,
                        },
                        PlannedEvent::Scroll {
                            dx: 0,
                            dy: num(it.next())? as i64,
                        },
                    ],
                    "type" => vec![PlannedEvent::Unicode {
                        text: it.next().ok_or("type TEXT")?.clone(),
                    }],
                    "press" => {
                        let keys: Vec<String> = it.next().ok_or("press KEYS")?.split('+').map(String::from).collect();
                        keys.iter()
                            .map(|k| PlannedEvent::KeyDown { key: k.clone() })
                            .chain(keys.iter().rev().map(|k| PlannedEvent::KeyUp { key: k.clone() }))
                            .collect()
                    }
                    "hold" => vec![PlannedEvent::KeyDown {
                        key: it.next().ok_or("hold KEY")?.clone(),
                    }],
                    "sleep" => vec![PlannedEvent::Sleep {
                        ms: num(it.next())? as u64,
                    }],
                    "held" => {
                        println!("held {:?}", input.held());
                        continue;
                    }
                    "release" => {
                        println!("released {:?}", input.release_all()?);
                        continue;
                    }
                    other => return Err(format!("unknown step {other}")),
                };
                match input.post(&events, Mode::Drive, target) {
                    Ok(via) => println!("{step}: {via}"),
                    Err(e) => println!("{step}: refused: {e}"),
                }
            }
            println!("held at exit {:?}", input.held());
            Ok(())
        }
        Some("watch") => {
            let secs: f64 = args.get(1).ok_or("watch SECONDS")?.parse().map_err(|_| "bad seconds")?;
            let mode = if args.len() > 3 { Mode::Drive } else { Mode::DryRun };
            let mut real = hyprland_backends(mode, None)?;
            let mut monitor = real.monitor.take().ok_or("no monitor")?;
            if let (Some(x), Some(y)) = (args.get(2), args.get(3)) {
                let (x, y): (f64, f64) = (x.parse().map_err(|_| "x")?, y.parse().map_err(|_| "y")?);
                for i in 0..10 {
                    let ev = [PlannedEvent::MouseMove {
                        x: x + 30.0 * i as f64,
                        y,
                    }];
                    real.backends.input.post(&ev, Mode::Drive, None)?;
                    std::thread::sleep(Duration::from_millis(60));
                }
                println!("agent moved the pointer 10 times");
            }
            let start = Instant::now();
            let mut n = 0;
            while start.elapsed().as_secs_f64() < secs {
                for e in monitor.drain() {
                    n += 1;
                    println!(
                        "{:.2}s user event {:?} at t {:.2}",
                        start.elapsed().as_secs_f64(),
                        e.kind,
                        e.t
                    );
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            println!("{n} user events");
            Ok(())
        }
        _ => Err("usage: info | grab OUT [NAME] | ax NAME | input STEP... | watch SECONDS [X Y]".into()),
    }
}
