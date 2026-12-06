use super::detail_row;
use crate::domain::file_entry::FileEntry;
use crate::infrastructure::windows::MediaMetadata;
use eframe::egui;
use rust_i18n::t;

/// Media metadata rows (Images/Videos): resolution, codecs, audio properties,
/// camera EXIF rows and music tags.
pub(super) fn render_media_rows(
    ui: &mut egui::Ui,
    file: &FileEntry,
    metadata: Option<&MediaMetadata>,
    is_metadata_loading: bool,
) {
    if is_metadata_loading {
        detail_row(ui, &t!("file_info.metadata"), |ui| {
            ui.add(egui::Label::new(t!("file_info.metadata_loading").to_string()).wrap());
        });
    } else if let Some(meta) = metadata {
        if let (Some(w), Some(h)) = (meta.width, meta.height) {
            detail_row(ui, &t!("file_info.resolution"), |ui| {
                ui.add(egui::Label::new(format!("{} x {} px", w, h)).wrap());
            });
        }

        if let Some(fmt) = &meta.format {
            detail_row(ui, &t!("file_info.format"), |ui| {
                ui.add(egui::Label::new(fmt.clone()).wrap());
            });
        }

        if let Some(codec) = &meta.video_codec {
            detail_row(ui, &t!("file_info.video_codec"), |ui| {
                ui.add(egui::Label::new(codec.clone()).wrap());
            });
        }

        if let Some(codec) = &meta.audio_codec {
            detail_row(ui, &t!("file_info.audio_codec"), |ui| {
                ui.add(egui::Label::new(codec.clone()).wrap());
            });
        }

        if let Some(br) = meta.audio_bitrate {
            detail_row(ui, &t!("file_info.audio_bitrate"), |ui| {
                ui.add(egui::Label::new(crate::infrastructure::windows::format_bitrate(br)).wrap());
            });
        }

        if let Some(channels) = meta.audio_channels {
            let channel_name = match channels {
                1 => t!("file_info.channel_mono").to_string(),
                2 => t!("file_info.channel_stereo").to_string(),
                6 => "5.1".to_string(),
                8 => "7.1".to_string(),
                _ => t!("file_info.channel_other").to_string(),
            };
            detail_row(ui, &t!("file_info.channels"), |ui| {
                ui.add(egui::Label::new(format!("{} ({})", channels, channel_name)).wrap());
            });
        }

        if let Some(d) = meta.duration_100ns {
            detail_row(ui, &t!("file_info.duration"), |ui| {
                ui.add(
                    egui::Label::new(crate::infrastructure::windows::format_media_duration(d))
                        .wrap(),
                );
            });
        }

        if let Some(fps) = meta.frame_rate {
            detail_row(ui, &t!("file_info.frame_rate"), |ui| {
                ui.add(egui::Label::new(format!("{:.2} fps", fps)).wrap());
            });
        }

        let mut bitrate_to_show = meta.bitrate;
        if bitrate_to_show.unwrap_or(0) == 0 {
            if let Some(d) = meta.duration_100ns {
                bitrate_to_show = crate::infrastructure::windows::approximate_bitrate(file.size, d);
            }
        }
        if let Some(bps) = bitrate_to_show.filter(|&b| b > 0) {
            detail_row(ui, &t!("file_info.bitrate"), |ui| {
                ui.add(
                    egui::Label::new(crate::infrastructure::windows::format_bitrate(bps)).wrap(),
                );
            });
        }

        if let Some(maker) = &meta.camera_maker {
            detail_row(ui, &t!("file_info.camera_maker"), |ui| {
                ui.add(egui::Label::new(maker.clone()).wrap());
            });
        }
        if let Some(model) = &meta.camera_model {
            detail_row(ui, &t!("file_info.camera_model"), |ui| {
                ui.add(egui::Label::new(model.clone()).wrap());
            });
        }
        if let Some(date) = &meta.date_taken {
            detail_row(ui, &t!("file_info.capture_date"), |ui| {
                ui.add(
                    egui::Label::new(crate::infrastructure::windows::format_metadata_date(date))
                        .wrap(),
                );
            });
        }
        if let Some(f) = &meta.f_stop {
            detail_row(ui, &t!("file_info.fstop"), |ui| {
                ui.add(egui::Label::new(f.clone()).wrap());
            });
        }
        if let Some(e) = &meta.exposure_time {
            detail_row(ui, &t!("file_info.exposure"), |ui| {
                ui.add(egui::Label::new(e.clone()).wrap());
            });
        }
        if let Some(iso) = meta.iso_speed {
            detail_row(ui, &t!("file_info.iso"), |ui| {
                ui.add(egui::Label::new(format!("ISO-{}", iso)).wrap());
            });
        }
        if let Some(f) = &meta.focal_length {
            detail_row(ui, &t!("file_info.focal_length"), |ui| {
                ui.add(egui::Label::new(f.clone()).wrap());
            });
        }
        if let Some(a) = &meta.max_aperture {
            detail_row(ui, &t!("file_info.aperture"), |ui| {
                ui.add(egui::Label::new(a.clone()).wrap());
            });
        }
        if let Some(m) = &meta.metering_mode {
            detail_row(ui, &t!("file_info.metering"), |ui| {
                ui.add(egui::Label::new(m.clone()).wrap());
            });
        }
        if let Some(f) = &meta.flash_mode {
            detail_row(ui, &t!("file_info.flash"), |ui| {
                ui.add(egui::Label::new(f.clone()).wrap());
            });
        }
        if let Some(s) = &meta.subject {
            detail_row(ui, &t!("file_info.subject"), |ui| {
                ui.add(egui::Label::new(s.clone()).wrap());
            });
        }
        if let Some(depth) = meta.color_depth {
            detail_row(ui, &t!("file_info.bit_depth"), |ui| {
                ui.add(egui::Label::new(format!("{} bits", depth)).wrap());
            });
        }
        if let Some(sr) = meta.audio_sample_rate {
            detail_row(ui, &t!("file_info.sample_rate"), |ui| {
                ui.add(egui::Label::new(format!("{} Hz", sr)).wrap());
            });
        }
        if let Some(title) = &meta.track_title {
            detail_row(ui, &t!("file_info.track_title"), |ui| {
                ui.add(egui::Label::new(title.clone()).wrap());
            });
        }
        if let Some(artist) = &meta.artist {
            detail_row(ui, &t!("file_info.artist"), |ui| {
                ui.add(egui::Label::new(artist.clone()).wrap());
            });
        }
        if let Some(album) = &meta.album {
            detail_row(ui, &t!("file_info.album"), |ui| {
                ui.add(egui::Label::new(album.clone()).wrap());
            });
        }
        if let Some(genre) = &meta.genre {
            detail_row(ui, &t!("file_info.genre"), |ui| {
                ui.add(egui::Label::new(genre.clone()).wrap());
            });
        }
        if let Some(year) = meta.year {
            detail_row(ui, &t!("file_info.year"), |ui| {
                ui.add(egui::Label::new(year.to_string()).wrap());
            });
        }
    }
}
