//! System clipboard (text and images) via arboard.

pub struct Clipboard(arboard::Clipboard);

impl Clipboard {
    pub fn new() -> crate::Result<Self> {
        arboard::Clipboard::new()
            .map(Self)
            .map_err(|e| crate::MediaError::Other(e.into()))
    }

    pub fn text(&mut self) -> Option<String> {
        self.0.get_text().ok()
    }

    pub fn set_text(&mut self, text: &str) -> crate::Result<()> {
        self.0
            .set_text(text.to_owned())
            .map_err(|e| crate::MediaError::Other(e.into()))
    }
}
