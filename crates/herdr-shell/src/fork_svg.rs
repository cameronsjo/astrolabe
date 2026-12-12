//! FORK(mermaid): drawings the app made, shown in a document.
//!
//! Mod `TextView` refuses `data:` images (upstream's rule). The one exception is an SVG the
//! app itself drew for a mod, such as a Mermaid diagram (`src/fork/mermaid.rs`): the drawing
//! code registers each SVG it hands out with [`allow_drawing`], and a `data:image/svg+xml`
//! image whose bytes match one is decoded in place. An SVG a document wrote itself matches
//! nothing and keeps upstream's refusal, so document content never reaches the SVG decoder
//! through this path.

use std::{
    collections::VecDeque,
    sync::{Mutex, PoisonError},
};

use data_url::DataUrl;
use sha2::{Digest, Sha256};

/// Drawings remembered; an older one no longer shows once this many newer ones were made.
const KEEP: usize = 256;
/// The largest drawing accepted.
const MAX_SVG_BYTES: usize = 4 * 1024 * 1024;

static DRAWN: Mutex<VecDeque<[u8; 32]>> = Mutex::new(VecDeque::new());

/// Lets a document show `svg` as a `data:image/svg+xml` image. Call it only with an SVG the
/// app produced and checked (no file, network or script references).
pub fn allow_drawing(svg: &[u8]) {
    if svg.len() > MAX_SVG_BYTES {
        return;
    }
    let hash: [u8; 32] = Sha256::digest(svg).into();
    let mut drawn = DRAWN.lock().unwrap_or_else(PoisonError::into_inner);
    if drawn.contains(&hash) {
        return;
    }
    if drawn.len() == KEEP {
        drawn.pop_front();
    }
    drawn.push_back(hash);
}

/// The bytes of `uri` when it is a `data:image/svg+xml` image of a drawing the app made.
/// `None` for anything else, which takes the normal, policy-checked path.
pub(crate) fn drawing(uri: &str) -> Option<Vec<u8>> {
    if !uri.get(..5)?.eq_ignore_ascii_case("data:") || uri.len() > MAX_SVG_BYTES * 3 {
        return None;
    }
    let url = DataUrl::process(uri).ok()?;
    let mime = url.mime_type();
    if mime.type_ != "image" || mime.subtype != "svg+xml" {
        return None;
    }
    let (bytes, _) = url.decode_to_vec().ok()?;
    let hash: [u8; 32] = Sha256::digest(&bytes).into();
    DRAWN
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(&hash)
        .then_some(bytes)
}

#[cfg(test)]
mod tests {
    use super::{allow_drawing, drawing};

    const SVG: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" data-test="fork-svg"/>"#;
    const URL: &str = "data:image/svg+xml;utf8,%3Csvg%20xmlns%3D%22http%3A%2F%2Fwww.w3.org%2F2000%2Fsvg%22%20data-test%3D%22fork-svg%22%2F%3E";

    #[test]
    fn only_drawings_the_app_made_take_the_local_path() {
        assert!(drawing(URL).is_none(), "not drawn yet");
        allow_drawing(SVG.as_bytes());
        assert_eq!(drawing(URL).as_deref(), Some(SVG.as_bytes()));
        // The same bytes under another label, or other bytes under this one, are refused.
        assert!(drawing(&URL.replace("image/svg+xml", "image/png")).is_none());
        assert!(drawing(&URL.replace("fork-svg", "other")).is_none());
        for other in [
            "data:image/svg+xml;base64,PHN2Zy8+",
            "https://example.com/a.svg",
            "file:///a.svg",
            "",
        ] {
            assert!(drawing(other).is_none(), "{other}");
        }
    }
}
