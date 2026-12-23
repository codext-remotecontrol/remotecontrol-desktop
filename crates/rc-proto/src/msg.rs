//! Messages inside an encrypted session (postcard encoded, then sealed).

use serde::{Deserialize, Serialize};

use crate::handshake::AuthMode;

/// What the viewer may do. The host decides and can change it during the session.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Permissions {
    pub control: bool,
    pub clipboard: bool,
    pub files: bool,
    pub audio: bool,
}

impl Default for Permissions {
    fn default() -> Self {
        Self {
            control: true,
            clipboard: true,
            files: true,
            audio: true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DisplayInfo {
    pub id: u32,
    pub name: String,
    /// Size in physical pixels.
    pub width: u32,
    pub height: u32,
    /// Backing scale factor (2.0 on Retina).
    pub scale: f32,
    /// Position in the global desktop, in physical pixels.
    pub x: i32,
    pub y: i32,
    pub primary: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Quality {
    /// Lowest latency: smaller picture, lower bitrate, up to the display's refresh rate.
    Speed,
    /// Default: adapts to the link.
    Balanced,
    /// Sharpest text: native resolution, higher bitrate.
    Quality,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    Back,
    Forward,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Codec {
    /// H.264 Annex B, constrained baseline / main, no B-frames.
    H264,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum ClipboardData {
    Text(String),
    /// PNG encoded image.
    Image(#[serde(with = "serde_bytes")] Vec<u8>),
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct DirEntry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    /// Unix milliseconds.
    pub modified: u64,
}

/// Where a received file goes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum FileDest {
    /// The receiver's Downloads folder.
    Downloads,
    /// A folder on the receiver (only honoured on the host when the viewer has the files permission).
    Dir(String),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum PathKind {
    Lan,
    Tailscale,
    Direct,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Msg {
    // ---- session setup (host -> viewer)
    /// First sealed message when the session is authorized.
    AuthOk {
        mode: AuthMode,
        permissions: Permissions,
    },
    /// First sealed message when the host user has to approve. The viewer shows the SAS meanwhile.
    AwaitingApproval,
    /// After AuthOk: what the host has.
    HostInfo {
        hostname: String,
        displays: Vec<DisplayInfo>,
        active_display: u32,
        codecs: Vec<Codec>,
        audio: bool,
    },
    PermissionsChanged(Permissions),

    // ---- video (host -> viewer)
    VideoConfig {
        display: u32,
        width: u32,
        height: u32,
        codec: Codec,
    },
    VideoFrame {
        seq: u32,
        key: bool,
        /// Capture time on the host, microseconds since session start.
        ts_us: u64,
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
    },
    /// Cursor position, normalized to the active display (0..1).
    CursorPos {
        x: f32,
        y: f32,
        visible: bool,
    },
    /// A cursor image; later `CursorRef` with the same id reuses it.
    CursorShape {
        id: u64,
        width: u16,
        height: u16,
        hot_x: u16,
        hot_y: u16,
        #[serde(with = "serde_bytes")]
        rgba: Vec<u8>,
    },
    CursorRef {
        id: u64,
    },

    // ---- audio (host -> viewer)
    AudioConfig {
        sample_rate: u32,
        channels: u8,
    },
    AudioFrame {
        ts_us: u64,
        #[serde(with = "serde_bytes")]
        opus: Vec<u8>,
    },

    // ---- viewer -> host control
    VideoAck {
        seq: u32,
    },
    RequestKeyframe,
    SelectDisplay {
        id: u32,
    },
    SetQuality {
        quality: Quality,
        /// 0 = up to the refresh rate of the host's display.
        max_fps: u8,
    },
    SetAudio {
        enabled: bool,
    },

    // ---- input (viewer -> host); coordinates normalized to the active display (0..1)
    MouseMove {
        x: f32,
        y: f32,
    },
    MouseButton {
        button: MouseButton,
        down: bool,
    },
    /// Scroll in pixels; positive dy scrolls content down (like DOM `deltaY`).
    Wheel {
        dx: f32,
        dy: f32,
    },
    /// A physical key by its DOM `KeyboardEvent.code` (e.g. "KeyA", "ShiftLeft", "Enter").
    Key {
        code: String,
        down: bool,
    },
    /// Text that has no physical key (IME, emoji, characters from another layout).
    Text {
        text: String,
    },
    /// Release every pressed key and button (viewer lost focus).
    ReleaseAll,
    /// Ctrl+Alt+Del on Windows hosts, nothing elsewhere.
    SecureAttention,

    // ---- both directions
    Clipboard(ClipboardData),
    Chat {
        text: String,
    },
    Ping {
        t: u64,
    },
    Pong {
        t: u64,
    },
    Bye {
        reason: String,
    },

    // ---- files (both directions)
    FileOffer {
        id: u32,
        name: String,
        size: u64,
        dest: FileDest,
    },
    FileAccept {
        id: u32,
    },
    FileReject {
        id: u32,
        reason: String,
    },
    FileChunk {
        id: u32,
        offset: u64,
        #[serde(with = "serde_bytes")]
        data: Vec<u8>,
    },
    /// The receiver confirms bytes written so far (flow control window).
    FileAck {
        id: u32,
        received: u64,
    },
    FileEnd {
        id: u32,
    },
    FileCancel {
        id: u32,
        reason: String,
    },
    /// Viewer browses the host's files (needs the files permission).
    ListDir {
        req: u32,
        path: String,
    },
    DirListing {
        req: u32,
        path: String,
        entries: Vec<DirEntry>,
        error: Option<String>,
    },
    /// Viewer asks the host to send a file; the host answers with FileOffer using this id.
    FetchFile {
        id: u32,
        path: String,
    },

    // ---- direct path (LAN / Tailscale)
    /// Host -> viewer: addresses where the host listens for a direct link of this session.
    Candidates {
        addrs: Vec<String>,
    },
    /// Sent as the last message on the old path; everything after it uses the new one.
    SwitchPath {
        to: Option<PathKind>,
    },

    // ---- appended in v1.1 (keep new variants at the end so older peers still decode the ones above)
    /// Host -> viewer: name of the video encoder in use ("videotoolbox", "openh264", ...), for the stats display.
    EncoderInfo {
        name: String,
    },
    /// A control message first sent on a direct link that died, sent again on the relay. `counter` is the packet
    /// counter it originally had; the receiver drops it if it already processed that counter.
    Resent {
        counter: u64,
        msg: Box<Msg>,
    },

    // ---- appended in v2.0.2. Peers before v2.0.2 drop these as undecodable; check `Features` before relying on them.
    /// Optional features this side supports ([`feature`]). The host sends it right after `HostInfo`, the viewer
    /// in answer to the host's. A peer that sends none supports none of them.
    Features {
        list: Vec<String>,
    },
    /// Viewer -> host: restart the computer (needs the control permission). Answered with `ActionResult`.
    Restart,
    /// Viewer -> host: lock the computer's screen now (needs the control permission). Answered with `ActionResult`.
    LockScreen,
    /// Host -> viewer: outcome of `Restart` (action "restart") or `LockScreen` (action "lock").
    ActionResult {
        action: String,
        error: Option<String>,
    },
    /// Host -> viewer: hardware addresses of the host's wired and wireless interfaces, for wake-on-LAN.
    WakeInfo {
        macs: Vec<[u8; 6]>,
    },
    /// Host -> viewer, as first sealed message instead of `AuthOk`: the permanent password was right and the host
    /// also wants a code from an authenticator app. `wrong` = the previous code was wrong. The viewer answers with
    /// `Features` at once (so the host knows it can ask) and later with `SecondFactor`.
    SecondFactorRequired {
        wrong: bool,
    },
    /// Viewer -> host: the 6-digit code. `trust` asks the host to skip the code for this viewer key for a while.
    SecondFactor {
        code: String,
        trust: bool,
    },
}

/// Names used in [`Msg::Features`].
pub mod feature {
    /// The host restarts on `Restart`.
    pub const RESTART: &str = "restart";
    /// The host locks its screen on `LockScreen`.
    pub const LOCK: &str = "lock";
    /// RemoteControl starts with the host's login session, so a viewer can reconnect after a restart.
    pub const AUTOSTART: &str = "autostart";
    /// The host sends `WakeInfo`.
    pub const WAKE_INFO: &str = "wake-info";
    /// Nobody is logged in there: view and control only, everything else comes with the login.
    pub const LOGIN_SCREEN: &str = "login-screen";
    /// The viewer can answer `SecondFactorRequired`.
    pub const SECOND_FACTOR: &str = "second-factor";
}

impl Msg {
    pub fn encode(&self) -> Vec<u8> {
        postcard::to_allocvec(self).expect("message encodes")
    }

    pub fn decode(bytes: &[u8]) -> crate::Result<Self> {
        Ok(postcard::from_bytes(bytes)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip() {
        let msgs = vec![
            Msg::AuthOk {
                mode: AuthMode::Approved,
                permissions: Permissions::default(),
            },
            Msg::VideoFrame {
                seq: 7,
                key: true,
                ts_us: 123,
                data: vec![0, 0, 0, 1, 0x67],
            },
            Msg::Key {
                code: "KeyA".into(),
                down: true,
            },
            Msg::Clipboard(ClipboardData::Text("hello".into())),
            Msg::Candidates {
                addrs: vec!["192.168.1.10:21118".into()],
            },
            Msg::EncoderInfo {
                name: "openh264".into(),
            },
            Msg::Resent {
                counter: 42,
                msg: Box::new(Msg::Chat {
                    text: "again".into(),
                }),
            },
            Msg::Features {
                list: vec![feature::RESTART.into(), feature::LOCK.into()],
            },
            Msg::Restart,
            Msg::LockScreen,
            Msg::ActionResult {
                action: "restart".into(),
                error: Some("no".into()),
            },
            Msg::WakeInfo {
                macs: vec![[0x00, 0x1b, 0x63, 0x84, 0x45, 0xe6]],
            },
            Msg::SecondFactorRequired { wrong: true },
            Msg::SecondFactor {
                code: "123456".into(),
                trust: true,
            },
        ];
        for m in msgs {
            assert_eq!(Msg::decode(&m.encode()).unwrap(), m);
        }
        // Variant indexes are the wire format: 2.0 ends with Resent (41), later ones only append.
        let index = |m: Msg| m.encode()[0];
        assert_eq!(index(Msg::RequestKeyframe), 12);
        assert_eq!(index(Msg::Bye { reason: "".into() }), 27);
        assert_eq!(
            index(Msg::Resent {
                counter: 0,
                msg: Box::new(Msg::ReleaseAll)
            }),
            41
        );
        assert_eq!(index(Msg::Features { list: vec![] }), 42);
        assert_eq!(
            index(Msg::SecondFactor {
                code: "".into(),
                trust: false
            }),
            48
        );
        let big = Msg::VideoFrame {
            seq: 1,
            key: false,
            ts_us: 0,
            data: vec![1; 100_000],
        }
        .encode();
        assert!(
            big.len() < 100_020,
            "bytes are not encoded element by element"
        );
    }
}
