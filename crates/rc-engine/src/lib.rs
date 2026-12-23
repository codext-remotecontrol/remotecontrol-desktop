//! Session engine of RemoteControl: the host service (this computer is shared), viewer sessions (control another
//! computer), and the transports between them (relay, LAN, Tailscale). See `README.md` for the API overview.

pub mod api;
mod audio;
mod channel;
mod clipsync;
mod direct;
mod files;
mod fsaccess;
pub mod host;
mod host_session;
pub mod identity;
mod link;
#[doc(hidden)]
pub mod mp4;
pub mod pipeline;
pub mod platform;
mod recorder;
pub mod relay;
pub mod screenshot;
pub mod totp;
pub mod trace;
pub mod video;
pub mod viewer;
pub mod wake;

pub use api::*;
pub use host::{DirectConfig, HostConfig, HostEventFn, HostService, HostState};
pub use identity::{ApprovedDevice, Identity, KnownHosts, TrustedViewers};
pub use pipeline::PipelineStats;
pub use platform::{
    ClipboardAccess, MemoryClipboard, Platform, PowerAction, SYNTHETIC_MACS, SyntheticFrameInfo,
    SyntheticHandles, SyntheticOptions, synthetic_frame_info,
};
pub use rc_proto::msg::ClipboardData;
pub use relay::{PresenceInfo, RelayCheck};
pub use viewer::{EventSink, VideoSink, ViewerOptions, ViewerSession};
