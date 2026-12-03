use std::io::Write;
use std::process::{Command, Stdio};

fn calc(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_calc"))
        .args(args)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run calc")
}

fn stdout(output: &std::process::Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn calc_with_stdin(args: &[&str], input: &[u8]) -> std::process::Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_calc"))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("failed to spawn calc");
    child
        .stdin
        .take()
        .expect("missing stdin")
        .write_all(input)
        .expect("failed to write stdin");
    child.wait_with_output().expect("failed to wait for calc")
}

static NEXT_CONFIG: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

fn calc_with_config(args: &[&str], contents: &str) -> std::process::Output {
    let dir = std::env::temp_dir().join(format!(
        "calc-config-test-{}-{}",
        std::process::id(),
        NEXT_CONFIG.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("calc")).unwrap();
    std::fs::write(dir.join("calc/config.toml"), contents).unwrap();

    let out = Command::new(env!("CARGO_BIN_EXE_calc"))
        .args(args)
        .env("XDG_CONFIG_HOME", &dir)
        .stdin(Stdio::null())
        .output()
        .expect("failed to run calc");

    std::fs::remove_dir_all(&dir).unwrap();
    out
}

#[test]
fn evaluates_arguments_as_one_expression() {
    let out = calc(&["2", "+", "3", "*", "4"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "14\n");
}

#[test]
fn supports_precision() {
    let out = calc(&["--precision", "4", "1/3"]);
    assert_eq!(stdout(&out), "0.3333\n");
}

#[test]
fn emits_json() {
    let out = calc(&["--json", "sqrt(2)"]);
    assert!(out.status.success());
    assert_eq!(
        stdout(&out),
        "{\"expression\":\"sqrt(2)\",\"value\":1.4142135623730951,\"display\":\"1.414213562373\"}\n"
    );
}

#[test]
fn invalid_expression_exits_with_1() {
    let out = calc(&["2+"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
    assert!(String::from_utf8_lossy(&out.stderr).contains("unexpected end of expression"));
}

#[test]
fn reads_piped_stdin() {
    let out = calc_with_stdin(&[], b"6 * 7\n");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");
}

#[test]
fn strips_a_utf8_bom_from_stdin() {
    let out = calc_with_stdin(&[], b"\xef\xbb\xbf6 * 7\n");
    assert!(out.status.success());
    assert_eq!(String::from_utf8_lossy(&out.stdout), "42\n");
}

#[test]
fn config_errors_are_runtime_failures() {
    let out = calc_with_config(&["1"], "precision = 99");
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("precision"));
}

#[test]
fn config_precision_applies() {
    let out = calc_with_config(&["1/3"], "precision = 3");
    assert!(out.status.success());
    assert_eq!(stdout(&out), "0.333\n");
}

#[test]
fn flags_override_config_precision() {
    let out = calc_with_config(&["--precision", "5", "1/3"], "precision = 2");
    assert!(out.status.success());
    assert_eq!(stdout(&out), "0.33333\n");
}

#[test]
fn help_and_version_succeed() {
    let out = calc(&["--help"]);
    assert!(out.status.success());
    assert!(stdout(&out).contains("Usage:"));

    let out = calc(&["--version"]);
    assert!(out.status.success());
    assert!(stdout(&out).starts_with("calc "));
}

#[test]
fn double_dash_stops_flag_parsing() {
    let out = calc(&["--", "-2 + 3"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "1\n");
}

#[test]
fn precision_zero_rounds_to_a_whole_number() {
    let out = calc(&["--precision", "0", "1.6"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "2\n");
}

#[test]
fn evaluates_one_expression_per_line() {
    let out = calc_with_stdin(&["--each"], b"1+1\n2*3\n\nbad+\n");
    assert_eq!(out.status.code(), Some(1));
    assert_eq!(stdout(&out), "2\n6\n");
    assert!(String::from_utf8_lossy(&out.stderr).contains("line 4"));
}

#[test]
fn each_mode_emits_one_json_object_per_line() {
    let out = calc_with_stdin(&["--each", "--json"], b"1+1\n0xff\n");
    assert!(out.status.success());
    assert_eq!(
        String::from_utf8_lossy(&out.stdout),
        concat!(
            "{\"expression\":\"1+1\",\"value\":2,\"display\":\"2\"}\n",
            "{\"expression\":\"0xff\",\"value\":255,\"display\":\"255\"}\n"
        )
    );
}

#[test]
fn each_mode_takes_no_expression() {
    let out = calc(&["--each", "1+1"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn prints_integers_in_another_base() {
    let out = calc(&["--base", "16", "255"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "0xff\n");

    let out = calc(&["--base", "2", "-5"]);
    assert!(out.status.success());
    assert_eq!(stdout(&out), "-0b101\n");

    let out = calc(&["--base", "16", "1.5"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("not an integer"));
}

#[test]
fn base_and_json_conflict() {
    let out = calc(&["--base", "16", "--json", "255"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn rejects_an_invalid_base() {
    let out = calc(&["--base", "37", "255"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid base"));
}

#[test]
fn rejects_excessive_nesting_without_crashing() {
    let expression = format!("{}1{}", "(".repeat(4096), ")".repeat(4096));
    let out = calc(&["--", &expression]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("nesting exceeds 256 levels"));
}

#[test]
fn rejects_an_invalid_attached_precision() {
    let out = calc(&["-pfoo", "1/3"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("invalid precision `foo`"));
}

#[test]
fn limits_stdin_input() {
    let out = calc_with_stdin(&[], &vec![b'1'; 1024 * 1024 + 1]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("stdin limit"));
}

#[cfg(unix)]
#[test]
fn rejects_non_utf8_arguments_without_panicking() {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;

    let out = Command::new(env!("CARGO_BIN_EXE_calc"))
        .arg(OsString::from_vec(vec![b'1', 0x80]))
        .stdin(Stdio::null())
        .output()
        .expect("failed to run calc");
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("valid UTF-8"));
}
