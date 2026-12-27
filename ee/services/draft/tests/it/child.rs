//! The child side of Apply for the tests. The name it is started by selects a fault, because the
//! runner passes only the private argument and no environment.
use std::io::{Read as _, Write as _};
use std::process::ExitCode;
use std::time::Duration;

fn main() -> ExitCode {
    let mut args = std::env::args_os();
    let program = std::path::PathBuf::from(args.next().unwrap());
    assert_eq!(args.next().unwrap(), linchpin_draft_service::apply_child::CHILD_ARG);
    let mut stdout = std::io::stdout();
    match program.file_name().unwrap().to_str().unwrap() {
        // Never reads stdin, so the parent cannot finish its write.
        "hang" => {
            std::fs::write(program.with_extension("pid"), std::process::id().to_string()).unwrap();
            std::thread::sleep(Duration::from_secs(600));
        }
        // The real child, after the test had time to change the draft.
        "slow" => {
            std::fs::write(program.with_extension(format!("started-{}", std::process::id())), "").unwrap();
            while !program.with_extension("go").exists() {
                std::thread::sleep(Duration::from_millis(5));
            }
            return linchpin_draft_service::apply_child::child_main();
        }
        "cpu" => {
            let one = rustix::process::Rlimit { current: Some(1), maximum: Some(2) };
            rustix::process::setrlimit(rustix::process::Resource::Cpu, one).unwrap();
            loop {
                std::hint::spin_loop();
            }
        }
        // Answers, then does not end.
        "linger" => {
            use std::os::fd::AsFd as _;
            stdout.write_all(b"D").unwrap();
            stdout.flush().unwrap();
            rustix::stdio::dup2_stdout(std::fs::File::open("/dev/null").unwrap().as_fd()).unwrap();
            std::thread::sleep(Duration::from_secs(600));
        }
        "panic" => panic!("synthetic"),
        "abort" => std::process::abort(),
        // A complete answer does not count when the child then fails.
        "late_failure" => {
            std::io::stdin().read_to_end(&mut Vec::new()).unwrap();
            stdout.write_all(b"R{\"code\":\"values\",\"at\":\"file\"}").unwrap();
            stdout.flush().unwrap();
            return ExitCode::FAILURE;
        }
        "empty" => {}
        "garbage" => stdout.write_all(b"synthetic garbage").unwrap(),
        "garbage_document" => stdout.write_all(b"Dsynthetic garbage").unwrap(),
        "short_list" => stdout.write_all(b"W\x09\x00\x00\x00[]").unwrap(),
        "unsafe_list" => stdout.write_all(b"W\x27\x00\x00\x00[{\"block\":\"some text\",\"field\":\"moving\"}]").unwrap(),
        "unknown_code" => stdout.write_all(b"R{\"code\":\"synthetic\",\"at\":\"file\"}").unwrap(),
        "unsafe_at" => stdout.write_all(b"R{\"code\":\"values\",\"at\":\"some document text\"}").unwrap(),
        "flood" => {
            while stdout.write_all(&[b'D'; 65536]).is_ok() {}
            return ExitCode::FAILURE;
        }
        "probe" => {
            let fds = std::fs::read_dir("/proc/self/fd").unwrap().count() - 1;
            let report = format!("env={} fds={fds} cwd={}", std::env::vars_os().count(), std::env::current_dir().unwrap().display());
            std::fs::write(program.with_extension("report"), report).unwrap();
            return ExitCode::FAILURE;
        }
        _ => return linchpin_draft_service::apply_child::child_main(),
    }
    ExitCode::SUCCESS
}
