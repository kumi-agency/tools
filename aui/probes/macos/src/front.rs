use crate::args::Args;
use crate::ipc;
use crate::mac::{env, fixture, fixture::Fx, v1, v2, v3};
use crate::out::{log_to, say, Run};
use serde_json::{json, Value};
use std::io::{BufRead, Read, Seek, SeekFrom, Write};
use std::path::PathBuf;
use std::process::Command;
use std::time::{Duration, SystemTime};

const DONE: &str = "__aui_probe_done__";
const BUILD: Option<&str> = option_env!("AUI_PROBE_BUILD");

pub fn main(a: Args) {
    if a.driver {
        if let Some(l) = &a.log {
            log_to(l);
        }
        env::PARENT.store(a.parent, std::sync::atomic::Ordering::Relaxed);
        measure(&a);
        say(DONE);
        return;
    }
    let context = if std::env::var_os("SSH_CONNECTION").is_some() {
        "ssh"
    } else {
        "local"
    };
    if a.cmd == "app" && !confirm(&a) {
        println!("好的，什么都没动。");
        return;
    }
    let names = fixtures_for(&a);
    let mut ready = vec![];
    for n in &names {
        if start_fixture(n) {
            ready.push(n.clone());
        }
    }
    if !names.is_empty() && ready.is_empty() {
        println!("没有可用的测试窗口。请先运行 ./build.sh");
        std::process::exit(1);
    }
    let mut args = a.raw.clone();
    if !ready.is_empty() {
        args.extend(["--only".into(), ready.join(",")]);
    }
    args.extend(["--context".into(), context.into(), "--driver".into()]);
    let ok = if a.via == "cli" {
        let me = std::env::current_exe().expect("exe");
        Command::new(me)
            .args(&args)
            .status()
            .is_ok_and(|s| s.success())
    } else {
        through_app(args)
    };
    for n in &ready {
        let _ = ipc::post(n, "quit", "");
    }
    for n in &ready {
        for _ in 0..20 {
            if ipc::live_state(n).is_none() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        let _ = std::fs::remove_dir_all(ipc::dir(n));
    }
    if ok && a.cmd == "app" {
        ask_person(&a);
    }
    if !ok {
        println!("\n❌ 测量程序中途退出了，前面已显示的结果都已保存。");
    }
    if !["check", "request", "inspect"].contains(&a.cmd.as_str()) {
        println!("\n结果在 ~/aui-probe-results/results.jsonl，把这一个文件发回来就行。");
    }
}

fn home_dir() -> PathBuf {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.canonicalize().ok())
        .and_then(|p| p.parent().map(PathBuf::from))
        .expect("exe dir")
}

fn fixtures_for(a: &Args) -> Vec<String> {
    let all: &[&str] = match a.cmd.as_str() {
        "v1" => &["appkit", "swiftui"],
        "v2" => &["appkit", "swiftui"],
        "v3" => &["appkit", "swiftui", "electron"],
        _ => return vec![],
    };
    if a.only.is_empty() {
        all.iter().map(|s| s.to_string()).collect()
    } else {
        a.only.clone()
    }
}

fn start_fixture(name: &str) -> bool {
    if ipc::live_state(name).is_some() {
        return true;
    }
    let _ = std::fs::remove_dir_all(ipc::dir(name));
    let dir = home_dir();
    let (app, extra) = match name {
        "appkit" => (dir.join("AuiFixtureAppKit.app"), None),
        "swiftui" => (dir.join("AuiFixtureSwiftUI.app"), None),
        _ => {
            let e = dir.join("../fixtures/electron");
            let e = e.canonicalize().unwrap_or(e);
            (e.join("node_modules/electron/dist/Electron.app"), Some(e))
        }
    };
    if !app.exists() {
        println!("⏭  测试窗口 {name} 还没有编译或安装，跳过它。");
        return false;
    }
    let mut c = Command::new("/usr/bin/open");
    c.args(["-g", "-n"]).arg(&app);
    if let Some(e) = extra {
        c.arg("--args").arg(e);
    }
    let _ = c.status();
    for _ in 0..100 {
        if ipc::live_state(name).is_some() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    println!("⏭  测试窗口 {name} 20 秒内没有启动，跳过它。");
    false
}

fn through_app(mut args: Vec<String>) -> bool {
    let app = home_dir().join("AuiProbe.app");
    if !app.exists() {
        println!("没有找到 AuiProbe.app。请先运行 ./build.sh");
        return false;
    }
    let _ = std::fs::create_dir_all(ipc::base());
    let log = ipc::base().join(format!("live-{}.log", std::process::id()));
    let _ = std::fs::write(&log, "");
    args.extend([
        "--log".into(),
        log.display().to_string(),
        "--parent".into(),
        std::process::id().to_string(),
    ]);
    let child = Command::new("/usr/bin/open")
        .args(["-g", "-n", "-W"])
        .arg(&app)
        .arg("--args")
        .args(&args)
        .spawn();
    let Ok(mut child) = child else {
        println!("打不开 AuiProbe.app。");
        return false;
    };
    let (mut at, mut tail, mut done) = (0u64, Vec::new(), false);
    loop {
        let ended = !matches!(child.try_wait(), Ok(None));
        if let Ok(mut f) = std::fs::File::open(&log) {
            let _ = f.seek(SeekFrom::Start(at));
            let mut buf = Vec::new();
            at += f.read_to_end(&mut buf).unwrap_or(0) as u64;
            tail.extend(buf);
            while let Some(i) = tail.iter().position(|b| *b == b'\n') {
                let line = String::from_utf8_lossy(&tail[..i]).into_owned();
                tail.drain(..=i);
                if line == DONE {
                    done = true;
                } else {
                    println!("{line}");
                }
            }
        }
        if done || ended {
            break;
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    let _ = std::fs::remove_file(&log);
    done
}

fn yes(question: &str) -> Option<bool> {
    print!("{question} [y/n] ");
    let _ = std::io::stdout().flush();
    let mut l = String::new();
    std::io::stdin().lock().read_line(&mut l).ok()?;
    match l.trim().to_lowercase().as_str() {
        "y" | "yes" | "是" => Some(true),
        "n" | "no" | "否" => Some(false),
        _ => None,
    }
}

fn confirm(a: &Args) -> bool {
    println!("将要对真实应用做这一件事：");
    println!("  应用：{}", a.bundle.as_deref().unwrap_or(""));
    println!(
        "  控件：{}{}",
        a.label.as_deref().unwrap_or(""),
        a.role
            .as_ref()
            .map(|r| format!("（{r}）"))
            .unwrap_or_default()
    );
    match &a.value {
        Some(v) => println!("  动作：把它的全部内容替换成“{v}”"),
        None => println!("  动作：点一下它"),
    }
    println!("不会自动恢复原样，点按钮的后果和你自己点一样。建议用一份不要紧的测试文档。");
    println!(
        "{}",
        if a.include_text {
            "你加了 --include-text：控件名和写入后的内容会存进结果文件。"
        } else {
            "控件名和内容不会存进结果文件。"
        }
    );
    yes("现在就做吗？") == Some(true)
}

fn ask_person(a: &Args) {
    let mut m = serde_json::Map::new();
    for (k, q) in v3::questions() {
        m.insert(k.into(), json!(yes(q)));
    }
    let _ = ipc::append_result(&json!({
        "run": header(a),
        "case": format!("v3.app.{}.person", a.bundle.as_deref().unwrap_or("")),
        "verdict": "info",
        "data": Value::Object(m),
    }));
}

fn header(a: &Args) -> Value {
    let now = SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    json!({
        "time": now, "cmd": a.cmd, "via": a.via, "context": a.context,
        "grant": a.grant, "build": BUILD, "note": a.note, "system": env::system(),
    })
}

fn measure(a: &Args) {
    env::init();
    let run = Run { head: header(a) };
    let known = [
        ("appkit", "agency.kumi.aui-probe.fixture.appkit"),
        ("swiftui", "agency.kumi.aui-probe.fixture.swiftui"),
        ("electron", "com.github.Electron"),
    ];
    let fixtures = || -> Vec<Fx> { a.only.iter().filter_map(|n| fixture::attach(n)).collect() };
    match a.cmd.as_str() {
        "check" => {
            say(&serde_json::to_string_pretty(&env::system()).unwrap_or_default());
            say(&serde_json::to_string_pretty(&env::access(&known)).unwrap_or_default());
        }
        "request" => {
            say("👉 接下来系统可能会弹出几个询问。27.3 上也可能一个都不弹，那就按说明手动添加。");
            let ax = env::ask_trust(None);
            env::pump(1.0);
            let one = env::ask_trust(Some(known[0].1));
            env::pump(1.0);
            let rec = objc2_core_graphics::CGRequestScreenCaptureAccess();
            env::pump(3.0);
            run.case(
                "v2.request",
                "info",
                json!({"ax": ax, "ax_for_appkit": one, "screen_capture": rec}),
                "已向系统请求授权。刚才弹出了哪些窗口，请记下来或截图",
            );
        }
        "v1" => {
            v2::report_access(&run, "v1", &[]);
            for fx in fixtures() {
                if fx.name == "electron" {
                    fx.wake_web_tree().ok();
                }
                say(&format!("\n── V1 {} ──", fx.name));
                v1::popups(&run, &fx);
                v1::states(&run, &fx, a.other_space && fx.name == "appkit");
            }
        }
        "v2" => {
            let grant = a.grant.clone().unwrap_or_default();
            let prefix = format!("v2.{grant}.{}", a.via);
            let fxs = fixtures();
            v2::report_access(&run, &prefix, &fxs);
            if a.locked {
                v2::locked(&run, &prefix, &fxs);
            } else {
                for fx in &fxs {
                    say(&format!("\n── V2 {} ──", fx.name));
                    v2::operations(&run, &prefix, fx, grant == "ask", !a.no_events);
                }
            }
        }
        "v3" => {
            v2::report_access(&run, "v3", &[]);
            for fx in fixtures() {
                say(&format!("\n── V3 {} ──（请先别碰键盘鼠标）", fx.name));
                v3::fixture(&run, &fx);
            }
        }
        "inspect" => v3::inspect(a.bundle.as_deref().unwrap_or("")),
        "app" => v3::real_app(
            &run,
            &v3::Plan {
                bundle: a.bundle.clone().unwrap_or_default(),
                role: a.role.clone(),
                label: a.label.clone().unwrap_or_default(),
                value: a.value.clone(),
                include_text: a.include_text,
            },
        ),
        _ => {}
    }
}
