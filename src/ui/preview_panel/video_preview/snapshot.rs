//! Immutable snapshot of the MPV playback state, read once per frame.

use crate::ui::components::MediaPreview;

/// Values used to render the video surface and its controls.
#[derive(Clone, Copy, Debug)]
pub(crate) struct PlaybackSnapshot {
    pub is_playing: bool,
    pub current_time: f64,
    pub duration: f64,
    pub volume: f32,
    pub is_muted: bool,
}

impl From<&MediaPreview> for PlaybackSnapshot {
    fn from(preview: &MediaPreview) -> Self {
        let state = preview.get_video_state();
        Self {
            is_playing: state.as_ref().map(|s| s.is_playing).unwrap_or(false),
            current_time: state.as_ref().map(|s| s.current_time).unwrap_or(0.0),
            duration: state.as_ref().map(|s| s.duration).unwrap_or(0.0),
            volume: state.as_ref().map(|s| s.volume).unwrap_or(1.0),
            is_muted: state.as_ref().map(|s| s.is_muted).unwrap_or(false),
        }
    }
}
