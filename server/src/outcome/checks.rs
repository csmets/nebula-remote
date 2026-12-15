//! The tests and builds a session ran, spotted in its Bash tool calls, and
//! whether they passed: an outcome card's "Checked". Agents pipe their checks
//! (`cargo test 2>&1 | tail -20`), which hides the exit code, so the output is
//! read for each tool's own verdict too. A project's own check recipe (#19)
//! would be recognized here, next to the built-in commands.

use serde::Serialize;
use std::path::Path;

/// How much of an output file's end is read for a verdict.
const TAIL_BYTES: u64 = 64 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Test,
    Build,
    /// Type checks, lints, `cargo check` and `clippy`.
    Lint,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Verdict {
    /// Started, no result yet: still running, or running in the background.
    Running,
    Passed,
    Failed,
    /// Never ran or can't tell: refused, interrupted, killed.
    Unknown,
}

/// One check a tool call ran.
#[derive(Debug, Clone, Serialize)]
pub struct Run {
    /// What ran, without its flags: `cargo test`, `npm run build`.
    pub label: String,
    pub kind: Kind,
    pub verdict: Verdict,
    /// The command's first line, as typed.
    pub command: String,
    pub at: Option<String>,
    /// Its tool call's place among the conversation's items.
    #[serde(skip)]
    pub item: usize,
}

/// The checks a shell command runs, in order, each once.
pub fn recognize(command: &str) -> Vec<(String, Kind)> {
    let mut found: Vec<(String, Kind)> = Vec::new();
    let mut heredoc: Option<String> = None;
    for line in command.lines() {
        // A heredoc's body is a script's text or a file's, not commands.
        if let Some(end) = &heredoc {
            if line.trim() == end {
                heredoc = None;
            }
            continue;
        }
        heredoc = heredoc_end(line);
        for segment in line.split([';', '|', '&', '(', ')', '`', '{', '}']) {
            if let Some(check) = check_in(segment) {
                if !found.iter().any(|(label, _)| *label == check.0) {
                    found.push(check);
                }
            }
        }
    }
    found
}

/// The word that ends a heredoc this line starts: `<<'EOF'`, `<<-EOF`.
fn heredoc_end(line: &str) -> Option<String> {
    let rest = line.split_once("<<")?.1;
    let rest = rest.strip_prefix('-').unwrap_or(rest).trim_start();
    if rest.starts_with('<') {
        return None; // a here-string, `<<<`
    }
    let word: String = rest.trim_start_matches(['\'', '"']).chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
    (!word.is_empty()).then_some(word)
}

/// The check one simple command runs, if any.
fn check_in(segment: &str) -> Option<(String, Kind)> {
    let words: Vec<&str> = segment.split_whitespace().collect();
    let mut i = 0;
    // Environment, and the wrappers that run what follows.
    loop {
        let w = *words.get(i)?;
        if is_assignment(w) {
            i += 1;
        } else if matches!(w, "time" | "nice" | "env" | "exec" | "command" | "xvfb-run" | "npx" | "bunx" | "dotenv" | "--") {
            i += 1;
            while words.get(i).is_some_and(|w| w.starts_with('-')) {
                i += 1;
            }
        } else if w == "timeout" {
            i += 1;
            while words.get(i).is_some_and(|w| w.starts_with('-')) {
                i += 1;
            }
            i += 1; // the duration
        } else if matches!(
            (w, words.get(i + 1).copied()),
            ("uv" | "poetry" | "pipenv" | "pdm", Some("run")) | ("bundle", Some("exec")) | ("pnpm" | "yarn", Some("exec" | "dlx"))
        ) {
            i += 2;
        } else {
            break;
        }
    }
    let program = program_name(words.get(i)?);
    let args: Vec<&str> = words[i + 1..].iter().copied().take_while(|w| !w.starts_with('>') && !w.starts_with("2>")).collect();
    let first = |skip_valued: &[&str]| first_word(&args, skip_valued);
    let label = |sub: &str| format!("{program} {sub}");
    match program {
        "cargo" => {
            let sub = first(&[
                "-p",
                "--package",
                "--manifest-path",
                "-j",
                "--jobs",
                "--target",
                "-F",
                "--features",
                "--profile",
                "-Z",
                "--config",
            ])?;
            match sub {
                "test" | "t" => Some(("cargo test".into(), Kind::Test)),
                "nextest" => Some(("cargo nextest".into(), Kind::Test)),
                "build" | "b" => Some(("cargo build".into(), Kind::Build)),
                "check" | "c" => Some(("cargo check".into(), Kind::Lint)),
                "clippy" => Some(("cargo clippy".into(), Kind::Lint)),
                "fmt" if args.contains(&"--check") => Some(("cargo fmt".into(), Kind::Lint)),
                _ => None,
            }
        }
        "npm" | "pnpm" | "yarn" | "bun" => {
            let valued = ["-w", "--workspace", "--filter", "-F", "-C", "--prefix", "--dir", "--cwd"];
            let sub = first(&valued)?;
            let script = match sub {
                "run" | "run-script" => args.iter().skip_while(|w| **w != sub).skip(1).find(|w| !w.starts_with('-')).copied()?,
                "test" | "t" => return Some((label("test"), Kind::Test)),
                // pnpm, yarn and bun run a script by its name alone.
                s if program != "npm" => s,
                _ => return None,
            };
            let kind = script_kind(script)?;
            let shown = if program == "npm" || sub == "run" { format!("{program} run {script}") } else { label(script) };
            Some((shown, kind))
        }
        "tsc" | "vue-tsc" if !args.iter().any(|a| matches!(*a, "--version" | "-v" | "--init" | "--help")) => {
            Some((program.to_string(), Kind::Lint))
        }
        "vitest" | "jest" | "mocha" | "ava" | "pytest" | "rspec" | "phpunit" => Some((program.to_string(), Kind::Test)),
        "playwright" if args.first() == Some(&"test") => Some(("playwright test".into(), Kind::Test)),
        "eslint" | "ruff" | "mypy" | "pyright" | "biome" | "golangci-lint" | "shellcheck" => Some((program.to_string(), Kind::Lint)),
        "python" | "python3" if args.first() == Some(&"-m") => match args.get(1).copied()? {
            m @ ("pytest" | "unittest") => Some((m.to_string(), Kind::Test)),
            m @ ("mypy" | "ruff") => Some((m.to_string(), Kind::Lint)),
            _ => None,
        },
        "go" => match first(&[])? {
            "test" => Some(("go test".into(), Kind::Test)),
            "build" => Some(("go build".into(), Kind::Build)),
            "vet" => Some(("go vet".into(), Kind::Lint)),
            _ => None,
        },
        "make" | "just" | "task" => {
            let target = first(&["-C", "-f", "-j", "--directory", "--file", "--justfile"])?;
            let kind = script_kind(target)?;
            Some((label(target), kind))
        }
        "dotnet" | "swift" | "mix" | "zig" | "deno" | "mvn" | "gradle" | "./gradlew" | "gradlew" => {
            let sub = first(&[])?;
            let kind = match sub {
                "test" => Kind::Test,
                "build" | "package" | "compile" => Kind::Build,
                "check" | "lint" | "verify" => Kind::Lint,
                _ => return None,
            };
            Some((label(sub), kind))
        }
        p if p.to_ascii_lowercase().starts_with("godot") && args.contains(&"--headless") => {
            if args.iter().any(|a| a.starts_with("--export")) {
                Some(("godot export".into(), Kind::Build))
            } else if args.iter().any(|a| matches!(*a, "--import" | "--editor" | "-e" | "--version")) {
                None
            } else {
                Some(("godot --headless".into(), Kind::Test))
            }
        }
        _ => None,
    }
}

/// `NAME=value`, set for the command that follows.
fn is_assignment(word: &str) -> bool {
    match word.split_once('=') {
        Some((name, _)) => {
            !name.is_empty()
                && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
                && !name.starts_with(|c: char| c.is_ascii_digit())
        }
        None => false,
    }
}

/// `./node_modules/.bin/vitest` and `~/.cargo/bin/cargo` by their names.
fn program_name(word: &str) -> &str {
    let word = word.trim_matches(|c| c == '"' || c == '\'');
    if matches!(word, "./gradlew") {
        return word;
    }
    word.rsplit('/').next().unwrap_or(word)
}

/// The first argument that isn't a flag (or a flag's value).
fn first_word<'a>(args: &[&'a str], valued: &[&str]) -> Option<&'a str> {
    let mut skip_next = false;
    for arg in args {
        if skip_next {
            skip_next = false;
            continue;
        }
        if arg.starts_with('+') {
            continue; // cargo +nightly
        }
        if arg.starts_with('-') {
            skip_next = valued.contains(arg);
            continue;
        }
        return Some(arg);
    }
    None
}

/// What a package script or make target named like this checks.
fn script_kind(name: &str) -> Option<Kind> {
    let base = name.split([':', '-', '.']).next().unwrap_or(name);
    match base {
        "test" | "tests" | "e2e" | "spec" | "unit" | "ci" => Some(Kind::Test),
        "build" | "compile" | "dist" | "release" => Some(Kind::Build),
        "check" | "typecheck" | "tsc" | "lint" | "types" | "verify" | "clippy" => Some(Kind::Lint),
        _ if name == "type-check" => Some(Kind::Lint),
        _ => None,
    }
}

/// A check's verdict from its tool result: what it printed, and whether
/// Claude marked the call failed (a non-zero exit, a refusal).
pub fn verdict(command: &str, output: &str, is_error: bool) -> Verdict {
    if output.starts_with("Command running in background") {
        return Verdict::Running;
    }
    let output = full_output(output);
    if is_error {
        let first = output.lines().next().unwrap_or("");
        if !first.starts_with("Exit code") {
            // Refused, interrupted, or a tool error: it didn't run.
            return Verdict::Unknown;
        }
        let rest = output.split_once('\n').map_or("", |(_, rest)| rest).trim();
        // `… | grep FAILED` finding nothing exits 1: no failures shown.
        if rest.is_empty() && first.trim() == "Exit code 1" && last_stage(command).starts_with("grep") {
            return Verdict::Unknown;
        }
        return Verdict::Failed;
    }
    if failed(&output) {
        Verdict::Failed
    } else {
        Verdict::Passed
    }
}

/// A background check's verdict, from the notification Claude gets when it
/// ends (`completed` / `failed`, `(exit code N)`) and its output file.
pub fn background_verdict(status: &str, summary: &str, output_file: Option<&str>) -> Verdict {
    let code = summary
        .rsplit_once("exit code ")
        .and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next())
        .and_then(|n| n.parse::<i32>().ok());
    let output = output_file.and_then(|p| read_tail(Path::new(p))).unwrap_or_default();
    match (status, code) {
        (_, Some(code)) if code != 0 => Verdict::Failed,
        ("failed", _) => Verdict::Failed,
        ("completed", _) | (_, Some(0)) => {
            if failed(&output) {
                Verdict::Failed
            } else {
                Verdict::Passed
            }
        }
        _ => Verdict::Unknown,
    }
}

/// The last command of a pipeline.
fn last_stage(command: &str) -> &str {
    // `| ` with its space: a grep pattern's own `a|b` isn't a pipe.
    command.lines().next_back().unwrap_or("").rsplit("| ").next().unwrap_or("").trim()
}

/// A large output is cut down to a preview in the transcript, with the whole
/// of it saved beside: its end holds the summary, so that's what's read.
fn full_output(output: &str) -> String {
    if output.starts_with("<persisted-output>") {
        if let Some(path) = output.split("saved to: ").nth(1).and_then(|rest| rest.lines().next()) {
            if let Some(tail) = read_tail(Path::new(path.trim())) {
                return tail;
            }
        }
    }
    output.to_string()
}

fn read_tail(path: &Path) -> Option<String> {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = std::fs::File::open(path).ok()?;
    let len = file.metadata().ok()?.len();
    file.seek(SeekFrom::Start(len.saturating_sub(TAIL_BYTES))).ok()?;
    let mut buf = Vec::new();
    file.read_to_end(&mut buf).ok()?;
    Some(String::from_utf8_lossy(&buf).into_owned())
}

/// Whether a check's output says it failed, in any of the ways the common
/// tools say so.
fn failed(output: &str) -> bool {
    if echoed_exit(output).is_some_and(|code| code != 0) {
        return true;
    }
    output.lines().any(|line| {
        let line = line.trim();
        line.starts_with("test result: FAILED")
            || line.starts_with("error: could not compile")
            || line.starts_with("error: test failed")
            || line.starts_with("error: process didn't exit successfully")
            || line.starts_with("error[E")
            || line.starts_with("npm ERR!")
            || line.starts_with("npm error")
            || line.contains("ERR_PNPM_")
            || line.starts_with("error Command failed")
            || line.starts_with("--- FAIL")
            || line.starts_with("FAIL\t")
            || line == "FAIL"
            || line.starts_with("FAILED ")
            || line.starts_with("SCRIPT ERROR")
            || line.contains("Parse Error:")
            || line.contains("Build FAILED")
            || ts_error(line)
            || counted_failures(line)
    })
}

/// `src/a.ts(3,5): error TS2322` / `src/a.ts:3:5 - error TS2322`.
fn ts_error(line: &str) -> bool {
    line.split("error TS").nth(1).is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
}

/// A summary counting failures: vitest's `Tests  2 failed (9)`, pytest's
/// `=== 1 failed, 3 passed ===`, `Found 3 errors`.
fn counted_failures(line: &str) -> bool {
    let words: Vec<&str> = line.split(|c: char| c.is_whitespace() || c == ',' || c == '|' || c == '(').filter(|w| !w.is_empty()).collect();
    words.windows(2).any(|pair| {
        let n = pair[0].parse::<u32>().ok().filter(|n| *n > 0);
        n.is_some()
            && matches!(pair[1], "failed" | "failing" | "errors" | "error")
            && (line.contains("Test")
                || line.contains("test")
                || line.starts_with('=')
                || line.starts_with("Found")
                || line.contains("passed"))
    })
}

/// The exit status agents print after a piped check: `exit=101`,
/// `build exit: 0`, `EXIT_CODE=1`. The last one wins.
fn echoed_exit(output: &str) -> Option<i32> {
    let lower = output.to_ascii_lowercase();
    let mut found = None;
    let mut from = 0;
    while let Some(at) = lower[from..].find("exit") {
        let start = from + at;
        from = start + 4;
        // A word of its own: not `exited` or `nonexistent`.
        if lower[..start].ends_with(|c: char| c.is_ascii_alphanumeric()) {
            continue;
        }
        let mut rest = &lower[start + 4..];
        for filler in ["_code", " code", "code", "_status", " status", "status"] {
            if let Some(r) = rest.strip_prefix(filler) {
                rest = r;
                break;
            }
        }
        let rest = rest.trim_start_matches([' ', '=', ':']);
        let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
        if digits.is_empty() || rest[digits.len()..].starts_with(|c: char| c.is_ascii_alphanumeric()) {
            continue;
        }
        found = digits.parse().ok();
    }
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    fn labels(command: &str) -> Vec<String> {
        recognize(command).into_iter().map(|(label, _)| label).collect()
    }

    #[test]
    fn recognizes_checks_inside_longer_commands() {
        assert_eq!(labels("cd server && cargo test 2>&1 | tail -20"), ["cargo test"]);
        assert_eq!(
            labels("cargo fmt -- --check && cargo nextest run -p services && cargo clippy --all-targets -- -D warnings"),
            ["cargo fmt", "cargo nextest", "cargo clippy"]
        );
        assert_eq!(labels("timeout 590 cargo check --all-features -p a --tests 2>&1 | grep error"), ["cargo check"]);
        assert_eq!(labels("cd web && npm run typecheck && npm run build"), ["npm run typecheck", "npm run build"]);
        assert_eq!(labels("RUST_LOG=debug cargo +nightly test -p x"), ["cargo test"]);
        assert_eq!(labels("pnpm --filter web build"), ["pnpm build"]);
        assert_eq!(labels("npx -y tsc --noEmit"), ["tsc"]);
        assert_eq!(labels("./node_modules/.bin/vitest run src"), ["vitest"]);
        assert_eq!(labels("python -m pytest -q tests/"), ["pytest"]);
        assert_eq!(labels("go test ./..."), ["go test"]);
        assert_eq!(labels("make check"), ["make check"]);
        assert_eq!(labels("godot --headless --path . -s tests/run.gd"), ["godot --headless"]);
        assert_eq!(labels("npm test"), ["npm test"]);
    }

    #[test]
    fn ignores_commands_that_only_mention_checks() {
        assert!(labels("git log --grep 'cargo test'").is_empty());
        assert!(labels("grep -rn tscn src | head").is_empty());
        assert!(labels("cat project.godot").is_empty());
        assert!(labels("npm install").is_empty());
        assert!(labels("npm run dev").is_empty());
        assert!(labels("cargo run -- serve").is_empty());
        assert!(labels("make install-service").is_empty());
        assert!(labels("godot --headless --import").is_empty());
        assert!(labels("tsc --version").is_empty());
        assert!(labels("python3 - <<'EOF'\nimport subprocess\nsubprocess.run('cargo test', shell=True)\nEOF").is_empty());
        assert_eq!(labels("cat > a.sh <<EOF\ncargo test\nEOF\nnpm run build"), ["npm run build"]);
    }

    #[test]
    fn reads_verdicts_from_exit_codes_and_output() {
        assert_eq!(verdict("cargo test", "running 3 tests\ntest result: ok. 3 passed; 0 failed", false), Verdict::Passed);
        assert_eq!(verdict("cargo test 2>&1 | tail", "test x ... FAILED\ntest result: FAILED. 2 passed; 1 failed", false), Verdict::Failed);
        assert_eq!(verdict("cargo build", "Exit code 101\nerror: could not compile `x`", true), Verdict::Failed);
        assert_eq!(
            verdict("npm run build 2>&1 | tail; echo \"build exit: ${PIPESTATUS[0]}\"", "built in 3s\nbuild exit: 0", false),
            Verdict::Passed
        );
        assert_eq!(
            verdict("cargo check 2>&1 | grep error; echo exit=$?", "error[E0432]: unresolved import\nexit=101", false),
            Verdict::Failed
        );
        assert_eq!(verdict("npx tsc --noEmit", "src/a.ts(3,5): error TS2322: Type 'x' is not assignable", false), Verdict::Failed);
        assert_eq!(verdict("npx vitest run", " Test Files  1 passed (1)\n      Tests  9 passed (9)", false), Verdict::Passed);
        assert_eq!(verdict("npx vitest run", " Test Files  1 failed (1)\n      Tests  2 failed | 7 passed (9)", false), Verdict::Failed);
        assert_eq!(verdict("pytest", "===== 1 failed, 3 passed in 0.2s =====", false), Verdict::Failed);
        assert_eq!(verdict("cargo test", "Permission for this command was denied", true), Verdict::Unknown);
        assert_eq!(verdict("cargo test 2>&1 | grep -E 'FAILED|panicked'", "Exit code 1", true), Verdict::Unknown);
        assert_eq!(
            verdict("cargo build", "Command running in background with ID: b1s2zvpmf. Output is being written to: /tmp/x", false),
            Verdict::Running
        );
        assert_eq!(verdict("cargo clippy", "warning: unused variable\n    Finished `dev` profile", false), Verdict::Passed);
    }

    #[test]
    fn background_checks_settle_from_their_notification() {
        assert_eq!(background_verdict("completed", "Background command \"Run tests\" completed (exit code 0)", None), Verdict::Passed);
        assert_eq!(background_verdict("failed", "Background command \"Run tests\" failed (exit code 101)", None), Verdict::Failed);
        assert_eq!(background_verdict("killed", "Background command \"Run tests\" was stopped", None), Verdict::Unknown);
    }

    #[test]
    fn finds_echoed_exit_codes() {
        assert_eq!(echoed_exit("ok\nexit=0"), Some(0));
        assert_eq!(echoed_exit("EXIT CODE: 2"), Some(2));
        assert_eq!(echoed_exit("build exit: 1\nlater exit=0"), Some(0));
        assert_eq!(echoed_exit("the process exited cleanly"), None);
        assert_eq!(echoed_exit("exit 3rd"), None);
    }
}
