use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::Value;

use super::repo::Repo;
use super::{aho, finish, isolate, json_error, printed, real};

pub const CHECK: &str = "aid cat < ../log; aid fail 101";
const LOG: &str = "test reads_a ... FAILED\ntest reads_b ... ok\n\ntest result: FAILED. 1 passed; \
                   1 failed; finished in 0.1s\n";

pub struct Work {
    pub root: PathBuf,
}

impl Drop for Work {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

impl Work {
    pub fn new(test: &str) -> Self {
        let root = std::env::temp_dir().join(format!("aho-{test}-{}", std::process::id()));
        for folder in ["a", "b", "tmp"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let root = real(&root);
        let repo = Repo {
            root: root.join("a"),
        };
        repo.run("git", &["init", "--quiet", "--initial-branch=main"]);
        repo.write("one.txt", "1\n");
        repo.write("two.txt", "1\n");
        repo.run("git", &["add", "--all"]);
        repo.run("git", &["commit", "--quiet", "--message=x"]);
        let work = Self { root };
        work.put("log", LOG);
        work
    }

    pub fn path(&self, name: &str) -> PathBuf {
        name.split('/')
            .fold(self.root.clone(), |path, part| path.join(part))
    }

    pub fn shown(&self, name: &str) -> String {
        self.path(name).display().to_string()
    }

    pub fn put(&self, name: &str, text: &str) {
        fs::write(self.path(name), text).unwrap();
    }

    pub fn prepare(&self, command: &mut Command, dir: &str) {
        isolate(command);
        command
            .current_dir(self.path(dir))
            .env("ASH_SESSION", "one")
            .env("ARD_STATE_DIR", self.path("state/ard"))
            .env("AHO_STATE_DIR", self.path("state/aho"));
        for name in ["TMPDIR", "TMP", "TEMP"] {
            command.env(name, self.path("tmp"));
        }
    }

    pub fn command(&self, args: &[&str]) -> Command {
        let mut command = aho(args);
        self.prepare(&mut command, "a");
        command
    }

    pub fn call(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    pub fn run(&self, args: &[&str]) -> String {
        printed(&self.call(args), args)
    }

    pub fn json(&self, args: &[&str]) -> Value {
        let json = self.run(&[args, &["--json"]].concat());
        serde_json::from_str(&json).unwrap()
    }

    pub fn given(&self, args: &[&str], input: &str) -> Output {
        finish(self.command(args), input)
    }

    pub fn fails(&self, args: &[&str], code: &str, message: &str) {
        let json = json_error(&self.call(&[args, &["--json"]].concat()), code);
        let found = json["error"]["message"].as_str().unwrap();
        assert!(found.contains(message), "{found}");
    }

    pub fn ash(&self, args: &[&str]) -> Output {
        let mut command = Command::new("ash");
        command.args(args);
        self.prepare(&mut command, "a");
        finish(command, "")
    }

    pub fn git(&self, args: &[&str]) {
        let repo = Repo {
            root: self.path("a"),
        };
        repo.run("git", args);
    }

    pub fn state(&self) -> PathBuf {
        self.path("state/aho/sessions/one.json")
    }
}
