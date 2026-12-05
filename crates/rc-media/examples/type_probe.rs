//! Types a fixed sequence into the frontmost app through the real injector, to check key injection end to end:
//! letters, arrows (once known to leave fn stuck), Enter, Shift, and Unicode text.
//! Expected text in an empty document: "hello cc\nABCäö€".
//!
//! cargo run -p rc-media --example type_probe -- 3   (seconds to wait before typing)

use std::time::Duration;

fn main() -> anyhow::Result<()> {
    let wait: u64 = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(3);
    std::thread::sleep(Duration::from_secs(wait));
    let mut inj = rc_media::open_injector()?;
    let mut tap = |code: &str| -> anyhow::Result<()> {
        inj.key(code, true)?;
        std::thread::sleep(Duration::from_millis(15));
        inj.key(code, false)?;
        std::thread::sleep(Duration::from_millis(15));
        Ok(())
    };
    for c in ["KeyH", "KeyE", "KeyL", "KeyL", "KeyO"] {
        tap(c)?;
    }
    for c in ["ArrowLeft", "ArrowLeft", "ArrowRight", "ArrowRight"] {
        tap(c)?;
    }
    for c in ["Space", "KeyC", "KeyC", "Enter"] {
        tap(c)?;
    }
    drop(tap);
    inj.key("ShiftLeft", true)?;
    for c in ["KeyA", "KeyB", "KeyC"] {
        inj.key(c, true)?;
        inj.key(c, false)?;
        std::thread::sleep(Duration::from_millis(15));
    }
    inj.key("ShiftLeft", false)?;
    inj.text("äö€")?;
    inj.release_all()?;
    println!("typed");
    Ok(())
}
