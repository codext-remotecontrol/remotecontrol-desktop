//! Keeps this computer awake for a while: `awake_probe <folder for the marker> <seconds> [in-use] [stay|crash]`.

use std::time::Duration;

use rc_service::awake::KeepAwake;

fn main() -> std::process::ExitCode {
    if let Some(code) = rc_service::handle_args(env!("CARGO_PKG_VERSION"), |_| 0.into()) {
        return code;
    }
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |flag: &str| args.iter().any(|a| a == flag);
    let [folder, seconds, ..] = &args[..] else {
        eprintln!("awake_probe <folder> <seconds> [in-use] [stay|crash]");
        return 2.into();
    };
    let seconds = seconds.parse().expect("seconds");
    let awake = KeepAwake::for_app(folder.as_ref(), seconds > 0, || println!("changed"));
    if let Err(e) = awake.allow(seconds > 0, "RemoteControl test") {
        println!("not allowed: {e}");
    }
    awake.set_in_use(has("in-use"));
    std::thread::sleep(Duration::from_millis(700));
    println!("{:?}", awake.status());
    std::thread::sleep(Duration::from_secs(seconds));
    if has("crash") {
        std::process::abort();
    }
    awake.stop(has("stay"));
    0.into()
}
