mod common;

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};

use common::{Bench, put};

#[test]
fn a_file_is_pulled() {
    let bench = Bench::new();
    let app = bench.put("api/target/app", "one");
    fs::set_permissions(&app, fs::Permissions::from_mode(0o755)).unwrap();
    let pull = |rest: &[&str]| bench.arc(&[&["pull", "box:api/target/app"], rest].concat());
    pull(&["app"]).ok().says("/near/app (3 B)");
    let near = bench.near.join("app");
    assert_eq!(fs::read(&near).unwrap(), b"one");
    assert_eq!(near.metadata().unwrap().permissions().mode() & 0o111, 0o111);
    fs::write(&app, "two").unwrap();
    pull(&["app"]).ok();
    assert_eq!(fs::read(&near).unwrap(), b"two");
    fs::write(&near, "mine").unwrap();
    pull(&["app"]).failed(125).says("\n  app").says("--force");
    assert_eq!(fs::read(&near).unwrap(), b"mine");
    pull(&["app", "--force"]).ok();
    fs::create_dir(bench.near.join("dir")).unwrap();
    pull(&["dir"]).ok();
    pull(&["new/"]).ok();
    for path in ["app", "dir/app", "new/app"] {
        assert_eq!(fs::read(bench.near.join(path)).unwrap(), b"two", "{path}");
    }
    bench
        .arc(&["pull", "box:gone", "x"])
        .failed(125)
        .says("there is no ")
        .says("/far/gone");
}

#[test]
fn a_directory_is_pulled_as_it_is() {
    let bench = Bench::new();
    bench.put("out/a", "a");
    bench.put("out/node_modules/b", "b");
    bench.put("out/deep/er/c", "c");
    symlink("a", bench.far.join("out/link")).unwrap();
    put(&bench.near, "got/other", "stays");
    let pull = || bench.arc(&["pull", "box:out", "got"]);
    pull().ok().says("pulled 4 files");
    for (path, text) in [
        ("a", "a"),
        ("node_modules/b", "b"),
        ("deep/er/c", "c"),
        ("link", "a"),
        ("other", "stays"),
    ] {
        assert_eq!(
            fs::read_to_string(bench.near.join("got").join(path)).unwrap(),
            text
        );
    }
    fs::remove_file(bench.far.join("out/a")).unwrap();
    bench.put("out/deep/er/c", "newer");
    pull().ok().says("pulled 1 file ");
    assert!(bench.near.join("got/a").exists());
}

#[test]
fn links_that_lead_out_are_refused() {
    let bench = Bench::new();
    bench.put("out/a", "a");
    for target in ["/etc/passwd", "../../x", "a/../../x"] {
        let link = bench.far.join("out/link");
        let _ = fs::remove_file(&link);
        symlink(target, &link).unwrap();
        bench
            .arc(&["pull", "box:out", "got"])
            .failed(125)
            .says("\n  link");
        assert!(!bench.near.join("got").exists(), "{target}");
    }
    let bench = Bench::new();
    bench.put("out/sub/a", "a");
    fs::create_dir(bench.near.join("outside")).unwrap();
    fs::create_dir(bench.near.join("got")).unwrap();
    symlink("../outside", bench.near.join("got/sub")).unwrap();
    bench
        .arc(&["pull", "box:out", "got", "--force"])
        .failed(125)
        .says("leads out");
    assert!(!bench.near.join("outside/a").exists());
}
