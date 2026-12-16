//! Text clipboard over the CLIPRDR channel. The backend only records what
//! the channel asks for and hands it to the session loop as [`Clip`]
//! messages; the loop answers on the channel (the backend cannot, it is
//! called from inside the channel's processing).
//!
//! Copy on the server: its format list arrives, the text is fetched at once
//! and put on the local clipboard. Copy here: the view offers the new local
//! text (`Command::CopyText`), the server fetches it when it pastes.

use ironrdp_cliprdr::backend::CliprdrBackend;
use ironrdp_cliprdr::pdu::{
    ClipboardFormat, ClipboardFormatId, ClipboardGeneralCapabilityFlags, FileContentsRequest,
    FileContentsResponse, FormatDataRequest, FormatDataResponse, LockDataId,
    OwnedFormatDataResponse,
};
use ironrdp_core::IntoOwned as _;
use tokio::sync::mpsc;

/// Largest clipboard text taken from the server (UTF-16 bytes). Anything
/// bigger is ignored, so a server cannot fill the memory of this PC.
pub const MAX_TEXT_BYTES: usize = 16 * 1024 * 1024;

/// What the session loop does for the channel.
#[derive(Debug)]
pub enum Clip {
    /// Offer our formats (the local text) to the server.
    Advertise,
    /// Ask the server for its text.
    Fetch,
    /// Answer the server's request for our data.
    Reply(OwnedFormatDataResponse),
    /// The server's text arrived.
    Text(String),
}

/// What IronRDP calls when something happens on the clipboard channel.
#[derive(Debug)]
pub struct Backend {
    tx: mpsc::UnboundedSender<Clip>,
    /// Local text offered to the server (`None`: nothing offered).
    local: Option<String>,
}

impl Backend {
    /// A backend without local text. `tx` leads to the session loop.
    pub fn new(tx: mpsc::UnboundedSender<Clip>) -> Self {
        Self { tx, local: None }
    }

    /// Sets the local text the next format request is answered with.
    pub fn set_local(&mut self, text: String) {
        self.local = Some(text);
    }

    /// Hands `clip` to the session loop, if that still runs.
    fn post(&self, clip: Clip) {
        let _ = self.tx.send(clip);
    }
}

/// The formats Rift offers: Unicode text only.
pub fn text_formats() -> [ClipboardFormat; 1] {
    [ClipboardFormat::new(ClipboardFormatId::CF_UNICODETEXT)]
}

/// Whether a server format list has text Rift can take.
pub fn has_text(formats: &[ClipboardFormat]) -> bool {
    formats
        .iter()
        .any(|f| f.id == ClipboardFormatId::CF_UNICODETEXT)
}

/// `text` with CRLF line ends, as Windows programs expect them on the
/// clipboard. Line ends that are CRLF already stay as they are.
pub fn to_windows_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_cr = false;
    for c in text.chars() {
        if c == '\n' && !prev_cr {
            out.push('\r');
        }
        prev_cr = c == '\r';
        out.push(c);
    }
    out
}

ironrdp_core::impl_as_any!(Backend);

impl CliprdrBackend for Backend {
    /// Only needed for copying files, which Rift does not offer.
    fn temporary_directory(&self) -> &str {
        ""
    }

    fn client_capabilities(&self) -> ClipboardGeneralCapabilityFlags {
        ClipboardGeneralCapabilityFlags::USE_LONG_FORMAT_NAMES
    }

    fn on_ready(&mut self) {}

    /// The channel starts up and wants to know what this PC has to offer.
    fn on_request_format_list(&mut self) {
        if self.local.is_some() {
            self.post(Clip::Advertise);
        }
    }

    fn on_process_negotiated_capabilities(&mut self, _: ClipboardGeneralCapabilityFlags) {}

    /// Something was copied on the server.
    fn on_remote_copy(&mut self, available_formats: &[ClipboardFormat]) {
        // The server owns the clipboard now; ours is no longer offered.
        self.local = None;
        if has_text(available_formats) {
            self.post(Clip::Fetch);
        }
    }

    /// Somebody pastes on the server. It must always get an answer, also when
    /// there is nothing to paste.
    fn on_format_data_request(&mut self, request: FormatDataRequest) {
        let reply = match (&self.local, request.format) {
            (Some(text), ClipboardFormatId::CF_UNICODETEXT) => {
                FormatDataResponse::new_unicode_string(&to_windows_text(text))
            }
            _ => FormatDataResponse::new_error(),
        };
        self.post(Clip::Reply(reply.into_owned()));
    }

    /// The text that `Clip::Fetch` asked for.
    fn on_format_data_response(&mut self, response: FormatDataResponse<'_>) {
        if response.is_error() || response.data().len() > MAX_TEXT_BYTES {
            return;
        }
        if let Ok(text) = response.to_unicode_string() {
            self.post(Clip::Text(text));
        }
    }

    fn on_file_contents_request(&mut self, _: FileContentsRequest) {}

    fn on_file_contents_response(&mut self, _: FileContentsResponse<'_>) {}

    fn on_lock(&mut self, _: LockDataId) {}

    fn on_unlock(&mut self, _: LockDataId) {}
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crlf_once() {
        assert_eq!(to_windows_text("a\nb\r\nc\r"), "a\r\nb\r\nc\r");
        assert_eq!(to_windows_text(""), "");
    }

    #[test]
    fn text_offer_and_answer() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut b = Backend::new(tx);
        // Nothing local: no offer.
        b.on_request_format_list();
        assert!(rx.try_recv().is_err());
        b.set_local("hi\n".into());
        b.on_request_format_list();
        assert!(matches!(rx.try_recv(), Ok(Clip::Advertise)));
        b.on_format_data_request(FormatDataRequest {
            format: ClipboardFormatId::CF_UNICODETEXT,
        });
        let Ok(Clip::Reply(r)) = rx.try_recv() else {
            panic!("reply expected");
        };
        assert_eq!(r.to_unicode_string().unwrap(), "hi\r\n");
        // Other formats are refused.
        b.on_format_data_request(FormatDataRequest {
            format: ClipboardFormatId::new(1),
        });
        let Ok(Clip::Reply(r)) = rx.try_recv() else {
            panic!("reply expected");
        };
        assert!(r.is_error());
    }

    #[test]
    fn remote_text_is_fetched_and_delivered() {
        let (tx, mut rx) = mpsc::unbounded_channel();
        let mut b = Backend::new(tx);
        b.set_local("old".into());
        b.on_remote_copy(&text_formats());
        assert!(matches!(rx.try_recv(), Ok(Clip::Fetch)));
        // The server owns the clipboard: our old text is not offered.
        b.on_request_format_list();
        assert!(rx.try_recv().is_err());
        b.on_format_data_response(FormatDataResponse::new_unicode_string("srv"));
        assert!(matches!(rx.try_recv(), Ok(Clip::Text(t)) if t == "srv"));
        // A list without text fetches nothing.
        b.on_remote_copy(&[ClipboardFormat::new(ClipboardFormatId::new(2))]);
        assert!(rx.try_recv().is_err());
    }
}
