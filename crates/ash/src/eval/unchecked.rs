use serde::Serialize;
use serde_json::Value;

use crate::cmdline::Script;
use crate::output::Target;
use crate::purpose::name_of;
use crate::session::Session;
use crate::verdict::Watched;

#[derive(Debug, Clone, Serialize)]
pub struct Unchecked {
    pub run: u64,
    pub dir: String,
    pub command: String,
    pub result: String,
    #[serde(skip)]
    pub is_test_or_build: bool,
    #[serde(skip)]
    pub has_failed: bool,
    #[serde(skip)]
    pub is_known: bool,
}

#[derive(Debug, Default)]
pub struct Results(Vec<Seen>);

#[derive(Debug)]
struct Seen {
    run: u64,
    has_failed: bool,
    is_result_read: bool,
    is_output_read: bool,
    is_mismatch_read: bool,
    is_known: bool,
}

impl Results {
    pub fn add(&mut self, value: &Value) {
        let code = value["code"]
            .as_i64()
            .filter(|_| value["failedTests"].is_array());
        let (Some(code), Some(run)) = (code, value["run"].as_u64()) else {
            return;
        };
        let has_failed = code != 0 && value["status"] != "stopped";
        let is_known = self.0.iter().any(|seen| seen.run == run);
        if (has_failed || value["mismatch"].is_string()) && !is_known {
            self.0.push(Seen {
                run,
                has_failed,
                is_result_read: false,
                is_output_read: false,
                is_mismatch_read: false,
                is_known: false,
            });
        }
    }

    pub fn read(&mut self, run: u64, key: &str) {
        let Some(at) = self.0.iter().position(|seen| seen.run == run) else {
            return;
        };
        let seen = &mut self.0[at];
        match key {
            "stdout" | "stderr" => seen.is_output_read = true,
            _ => {
                seen.is_mismatch_read |= key == "mismatch";
                if !std::mem::replace(&mut seen.is_result_read, true) && seen.has_failed {
                    self.0.iter_mut().for_each(|seen| seen.is_known = true);
                }
            }
        }
    }

    pub fn unchecked(&self, session: &Session, has_ended_early: bool) -> Vec<Unchecked> {
        let found = self.0.iter().filter_map(|seen| {
            let is_checked = match seen.has_failed {
                true => seen.is_result_read,
                false => seen.is_mismatch_read,
            };
            let record = session.load(seen.run).filter(|_| !is_checked)?;
            let script = &record.job.script;
            let is_test_or_build = !Watched::of(script).runners.is_empty();
            let code = record.outcome.code();
            let is_used = seen.is_output_read && !has_ended_early;
            if !is_test_or_build && (is_used || code == Some(1) && answers_by_code(script)) {
                return None;
            }
            let target = Target::new(&record.job, record.now());
            Some(Unchecked {
                run: seen.run,
                dir: target.dir.clone(),
                command: script.source(),
                result: target.end(),
                is_test_or_build,
                has_failed: seen.has_failed,
                is_known: seen.is_known,
            })
        });
        found.collect()
    }
}

fn answers_by_code(script: &Script) -> bool {
    const NAMES: [&str; 15] = [
        "[", "cmp", "command", "diff", "egrep", "fgrep", "git", "grep", "jj", "jq", "pgrep", "rg",
        "test", "type", "which",
    ];
    let commands = script.steps.iter().flat_map(|step| &step.commands);
    let mut programs = commands.filter_map(|command| command.argv.first());
    programs.any(|program| NAMES.contains(&name_of(&program.shown())))
}
