//! Which of Main's layers are on screen: the one answer the live pane's lights, the Remote's
//! `/v1/status/layers` and Companion all read, so they can't disagree.

use serde::Serialize;

/// What Main shows now, as the lights show it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Lit {
    pub slide: bool,
    pub media: bool,
    pub audio: bool,
    pub black: bool,
}

/// What decides the lights, read from Main's state.
#[derive(Debug, Clone, Copy, Default)]
pub struct Facts {
    /// A slide is on the slide layer (shown and not cleared).
    pub slide_up: bool,
    /// That slide draws nothing over the picture up (no text boxes, and its fill gives way to the picture):
    /// a picture-only slide, which is a background.
    pub slide_draws_nothing: bool,
    /// A picture or video is on the media layer.
    pub media_up: bool,
    /// The slide up is video-style trivia, which counts as media.
    pub trivia_up: bool,
    pub audio_up: bool,
    pub black: bool,
    /// The live item went to other screens only: what Main keeps showing stays lit.
    pub excluded: bool,
}

impl Lit {
    pub fn of(f: Facts) -> Lit {
        Lit {
            slide: f.excluded || (f.slide_up && !f.black && !f.trivia_up && !f.slide_draws_nothing),
            media: (f.media_up || f.trivia_up) && !f.black,
            audio: f.audio_up,
            black: f.black,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(f: Facts) -> (bool, bool) {
        let l = Lit::of(f);
        (l.slide, l.media)
    }

    #[test]
    fn words_and_pictures_light_their_own_layer() {
        assert_eq!(lit(Facts::default()), (false, false));
        assert_eq!(lit(Facts { slide_up: true, ..Default::default() }), (true, false));
        assert_eq!(lit(Facts { media_up: true, ..Default::default() }), (false, true));
        // Words over a picture: both.
        assert_eq!(lit(Facts { slide_up: true, media_up: true, ..Default::default() }), (true, true));
    }

    #[test]
    fn a_picture_only_slide_is_a_background() {
        assert_eq!(lit(Facts { slide_up: true, slide_draws_nothing: true, media_up: true, ..Default::default() }), (false, true));
    }

    #[test]
    fn video_trivia_counts_as_media() {
        assert_eq!(lit(Facts { slide_up: true, trivia_up: true, ..Default::default() }), (false, true));
    }

    #[test]
    fn black_puts_out_both_and_lights_black() {
        let l = Lit::of(Facts { slide_up: true, media_up: true, audio_up: true, black: true, ..Default::default() });
        assert_eq!(l, Lit { slide: false, media: false, audio: true, black: true });
    }

    #[test]
    fn main_kept_while_the_live_item_went_elsewhere_stays_lit() {
        assert_eq!(lit(Facts { excluded: true, ..Default::default() }), (true, false));
    }
}
