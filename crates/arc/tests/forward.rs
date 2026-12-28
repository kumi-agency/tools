mod common;

use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream};
use std::thread;
use std::time::Duration;

use common::{Bench, Setup, until};

fn shout(listener: TcpListener) {
    thread::spawn(move || {
        for stream in listener.incoming() {
            let mut stream = stream.unwrap();
            thread::spawn(move || {
                let mut piece = [0; 4096];
                while let Ok(count @ 1..) = stream.read(&mut piece) {
                    piece[..count].make_ascii_uppercase();
                    if stream.write_all(&piece[..count]).is_err() {
                        return;
                    }
                }
            });
        }
    });
}

fn server() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    shout(listener);
    port
}

fn free() -> u16 {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.local_addr().unwrap().port()
}

fn say(port: u16, text: &str) -> String {
    let Ok(mut stream) = TcpStream::connect(("127.0.0.1", port)) else {
        return "refused".to_owned();
    };
    stream
        .set_read_timeout(Some(Duration::from_secs(10)))
        .unwrap();
    let _ = stream.write_all(text.as_bytes());
    let _ = stream.shutdown(Shutdown::Write);
    let mut answer = String::new();
    let _ = stream.read_to_string(&mut answer);
    answer
}

fn open(bench: &Bench, route: &str) -> u16 {
    let opened = bench
        .arc(&["forward", "-n", "box", route, "--json"])
        .ok()
        .json();
    u16::try_from(opened["data"]["port"].as_u64().unwrap()).unwrap()
}

fn end(bench: &Bench) {
    bench.arc(&["forward", "--stop", "--all"]).ok();
}

#[test]
fn a_port_leads_to_the_node_until_it_is_stopped() {
    let bench = Bench::new();
    let far = server();
    let opened = bench.arc(&["forward", "-n", "box", &format!("0:{far}"), "--json"]);
    let opened = opened.ok().json();
    let data = &opened["data"];
    assert_eq!(data["answers"], true, "{opened}");
    assert_eq!(data["target"], format!("localhost:{far}"));
    let port = u16::try_from(data["port"].as_u64().unwrap()).unwrap();
    for address in data["listen"].as_array().unwrap() {
        let address: std::net::SocketAddr = address.as_str().unwrap().parse().unwrap();
        assert!(address.ip().is_loopback(), "{opened}");
    }
    assert_eq!(say(port, "hello"), "HELLO");
    let much = "abc ".repeat(500_000);
    assert_eq!(say(port, &much), much.to_uppercase());
    let answers: Vec<String> = thread::scope(|scope| {
        let threads: Vec<_> = (0..30)
            .map(|index| scope.spawn(move || say(port, &format!("n{index}"))))
            .collect();
        threads.into_iter().map(|one| one.join().unwrap()).collect()
    });
    let expected: Vec<String> = (0..30).map(|index| format!("N{index}")).collect();
    assert_eq!(answers, expected);

    let route = format!("{port}:{far}");
    assert_eq!(open(&bench, &route), port);
    let listed = bench.arc(&["forward", "--list"]).ok();
    assert_eq!(listed.out.lines().count(), 1, "{listed:?}");
    listed
        .says(&format!("127.0.0.1:{port}"))
        .says(&format!("-> box localhost:{far}"));

    let mut idle = TcpStream::connect(("127.0.0.1", port)).unwrap();
    idle.write_all(b"x").unwrap();
    let mut one = [0];
    idle.read_exact(&mut one).unwrap();
    bench
        .arc(&["forward", "--stop", &port.to_string()])
        .ok()
        .says("stopped");
    assert_eq!(idle.read(&mut one).unwrap_or(0), 0);
    assert_eq!(say(port, "hello"), "refused");
    bench.arc(&["forward", "--list"]).ok().says("no forwards");
    bench
        .arc(&["forward", "--stop", &port.to_string()])
        .failed(125)
        .says("no forward has port");
}

#[test]
fn it_works_again_after_the_network_was_gone() {
    let bench = Bench::new();
    let port = open(&bench, &format!("0:{}", server()));
    assert_eq!(say(port, "a"), "A");
    bench.gate.close();
    assert_eq!(say(port, "b"), "");
    until("the problem is noted", || {
        let listed = bench.arc(&["forward", "--list"]);
        listed.out.contains("the last connection failed")
    });
    bench.gate.open();
    until("works again", || say(port, "c") == "C");
    until("the problem is gone", || {
        !bench.arc(&["forward", "--list"]).out.contains("failed")
    });
    end(&bench);
}

#[test]
fn a_server_can_start_later() {
    let bench = Bench::new();
    let far = free();
    let opened = bench
        .arc(&["forward", "-n", "box", &format!("0:{far}")])
        .ok();
    let opened = opened.says("cannot connect").says("Connection refused");
    let port = opened
        .out
        .split([':', ',', ' '])
        .filter_map(|word| word.parse::<u16>().ok());
    let port = port.into_iter().next().unwrap();
    assert_eq!(say(port, "a"), "");
    until("the problem is noted", || {
        let listed = bench.arc(&["forward", "--list"]);
        let reason = match cfg!(windows) {
            true => "there: Connection refused",
            false => "most likely nothing listens yet",
        };
        listed.out.contains(reason)
    });
    shout(TcpListener::bind(("127.0.0.1", far)).unwrap());
    until("answers", || say(port, "a") == "A");
    end(&bench);
}

#[test]
fn a_port_that_is_taken_is_not_shared() {
    let bench = Bench::new();
    let (far, other) = (server(), server());
    let taken = bench
        .arc(&["forward", "-n", "box", &far.to_string()])
        .failed(125);
    taken
        .says("in use")
        .says(&format!("arc forward -n box 0:{far}"));
    let port = open(&bench, &format!("0:{far}"));
    let route = format!("{port}:{other}");
    let taken = bench.arc(&["forward", "-n", "box", &route]).failed(125);
    taken
        .says("taken by another forward")
        .says(&format!("box localhost:{far}"));
    assert_eq!(say(port, "a"), "A");

    let as_other = |args: &[&str]| {
        let mut command = bench.command(args);
        command.env("ARC_SESSION", "other");
        common::finish(command)
    };
    let port = port.to_string();
    as_other(&["forward", "--stop", &port])
        .failed(125)
        .says("belongs to session test");
    as_other(&["forward", "--stop", "--all"])
        .ok()
        .says("no forwards of this session");
    as_other(&["forward", "--list"]).ok().says("(session test");
    bench
        .arc(&["node", "rm", "box"])
        .failed(125)
        .says("forward --stop");
    as_other(&["forward", "--stop", &port, "--force"])
        .ok()
        .says("stopped");
}

#[test]
fn an_ssh_server_can_forbid_it() {
    let bench = Bench::with(Setup {
        daemon: "AllowTcpForwarding no",
        ..Setup::default()
    });
    let route = format!("0:{}", server());
    let refused = bench
        .arc(&["forward", "-n", "box", &route, "--json"])
        .failed(125)
        .json();
    assert_eq!(refused["error"]["code"], "forward", "{refused}");
    bench.gate.close();
    let refused = bench
        .arc(&["forward", "-n", "box", &route, "--json"])
        .failed(125)
        .json();
    assert_eq!(refused["error"]["code"], "unreachable", "{refused}");
    bench.arc(&["forward", "--list"]).ok().says("no forwards");
}

#[test]
fn a_call_has_to_be_clear() {
    let bench = Bench::new();
    for (args, says) in [
        (&["8080"][..], "name the node with -n"),
        (&["-n", "box"], "give one port"),
        (&["-n", "box", "a"], "is no port"),
        (&["-n", "box", "db:80"], "LOCAL:HOST:PORT"),
        (&["-n", "none", "80"], "none"),
        (&["--stop"], "name the port here"),
        (&["--list", "--stop"], "cannot be used"),
        (&["-n", "box", "80", "--listen", "x"], "--listen"),
    ] {
        let args = [&["forward"], args].concat();
        bench.arc(&args).failed(125).says(says);
    }
}
