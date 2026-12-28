use std::fs::OpenOptions;
use std::io::{self, Read, Write};
use std::net::TcpListener;
use std::process::{Command, Stdio, exit};
use std::time::Duration;
use std::{env, thread};

fn main() {
    #[cfg(unix)]
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_DFL);
    }
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let mut out = io::stdout().lock();
    match args[..] {
        ["args", ref rest @ ..] => {
            for arg in rest {
                writeln!(out, "[{arg}]").unwrap();
            }
        }
        ["out", text] => writeln!(out, "{text}").unwrap(),
        ["err", text] => eprintln!("{text}"),
        ["both"] => {
            for n in 0..50 {
                writeln!(out, "out {n}").unwrap();
                out.flush().unwrap();
                eprintln!("err {n}");
            }
        }
        ["fail", code] => exit(code.parse().unwrap()),
        ["fail", code, text] => {
            writeln!(out, "{text}").unwrap();
            exit(code.parse().unwrap());
        }
        ["wait-or-fail", file, code] => {
            while std::fs::exists(file).unwrap() {
                sleep("5");
            }
            exit(code.parse().unwrap());
        }
        ["cat"] | ["apply"] => drop(io::copy(&mut io::stdin(), &mut out)),
        ["upper"] => {
            let mut text = String::new();
            io::stdin().read_to_string(&mut text).unwrap();
            write!(out, "{}", text.to_uppercase()).unwrap();
        }
        ["head"] => {
            let mut line = String::new();
            io::stdin().read_line(&mut line).unwrap();
            write!(out, "{line}").unwrap();
        }
        ["flood"] => loop {
            if writeln!(out, "y").is_err() {
                exit(1);
            }
        },
        ["env", name] => {
            let value = env::var(name).unwrap_or("(none)".to_owned());
            writeln!(out, "{name}={value}").unwrap();
        }
        ["pwd"] => writeln!(out, "{}", env::current_dir().unwrap().display()).unwrap(),
        ["sleep", millis] => sleep(millis),
        ["note", file, text] => {
            append(file, &format!("{text}\n"));
        }
        ["hold", file, millis] => {
            note(file);
            writeln!(out, "holding").unwrap();
            out.flush().unwrap();
            sleep(millis);
        }
        #[cfg(unix)]
        ["escape", file, millis] => {
            assert!(unsafe { libc::setsid() } > 0);
            note(file);
            writeln!(out, "holding").unwrap();
            out.flush().unwrap();
            sleep(millis);
        }
        ["nest", file, millis] => {
            note(file);
            let mut inner = Command::new(env::current_exe().unwrap());
            let mut inner = inner.args(["hold", file, millis]).spawn().unwrap();
            inner.wait().unwrap();
        }
        ["leave", file, millis, ref quiet @ ..] => {
            let mut inner = Command::new(env::current_exe().unwrap());
            inner.args(["hold", file, millis]);
            if !quiet.is_empty() {
                inner.stdin(Stdio::null());
                inner.stdout(Stdio::null()).stderr(Stdio::null());
            }
            #[allow(clippy::zombie_processes, reason = "it goes away right after")]
            inner.spawn().unwrap();
            while !std::path::Path::new(file).exists() {
                sleep("5");
            }
            writeln!(out, "left").unwrap();
        }
        ["serve", file, port, millis] => {
            note(file);
            writeln!(out, "starting").unwrap();
            out.flush().unwrap();
            sleep(millis);
            let listener = TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
            writeln!(out, "\u{1b}[32mlistening on {port}\u{1b}[0m").unwrap();
            out.flush().unwrap();
            for connection in listener.incoming() {
                drop(connection);
            }
        }
        ["http", port, ref answers @ ..] => {
            let listener = TcpListener::bind(format!("127.0.0.1:{port}")).unwrap();
            let mut held = Vec::new();
            for (count, connection) in listener.incoming().enumerate() {
                let mut connection = connection.unwrap();
                let answer = answers[count.min(answers.len() - 1)];
                if answer == "hang" {
                    held.push(connection);
                    continue;
                }
                let mut request = [0; 1024];
                let length = std::io::Read::read(&mut connection, &mut request).unwrap_or(0);
                let request = String::from_utf8_lossy(&request[..length]).into_owned();
                writeln!(out, "{}", request.lines().next().unwrap_or_default()).unwrap();
                out.flush().unwrap();
                let _ = write!(
                    connection,
                    "HTTP/1.1 {answer} X\r\nLocation: /other\r\nContent-Length: 0\r\n\r\n"
                );
            }
        }
        ["touch", file] => append(file, ""),
        ["print", file] => {
            for piece in std::fs::read(file).unwrap().chunks(10_000) {
                out.write_all(piece).unwrap();
                out.flush().unwrap();
            }
        }
        ["print", file, code] => {
            out.write_all(&std::fs::read(file).unwrap()).unwrap();
            out.flush().unwrap();
            exit(code.parse().unwrap());
        }
        _ => {
            eprintln!("aid does not know {args:?}");
            exit(99);
        }
    }
}

fn sleep(millis: &str) {
    thread::sleep(Duration::from_millis(millis.parse().unwrap()));
}

fn note(file: &str) {
    append(file, &format!("{}\n", std::process::id()));
}

fn append(file: &str, text: &str) {
    let mut options = OpenOptions::new();
    let mut file = options.append(true).create(true).open(file).unwrap();
    file.write_all(text.as_bytes()).unwrap();
}
