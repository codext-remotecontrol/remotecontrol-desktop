//! OpenH264 software encoder and decoder.

use crate::*;

pub struct OpenH264Decoder;

impl OpenH264Decoder {
    pub fn new() -> Result<Self> {
        Err(MediaError::Unsupported("openh264 decoder not implemented yet"))
    }
}

impl VideoDecoder for OpenH264Decoder {
    fn decode(&mut self, _annex_b: &[u8]) -> Result<Option<DecodedFrame>> {
        Ok(None)
    }
}
