//! Home mixes: the Random mix size and the genre mix buttons, each a name
//! and the words that pick its genres.
use super::{RowText, filtered_row, section, section_matches, slider_value_style};
use crate::settings::{GenreMix, MixSettings};
use crate::{app::App, theme, ui::widgets};
use egui::{CornerRadius, Frame, Margin};

const SECTION: &str = "Home mixes";
/// A mix's name field, padding included.
const NAME_WIDTH: f32 = 130.0;
/// A field's inner margin on both sides.
const FIELD_PADDING: f32 = 20.0;
/// The remove button beside each mix.
const REMOVE_WIDTH: f32 = 32.0;

/// The genre words typed into a mix's field, without blanks.
pub(crate) fn parse_matches(text: &str) -> Vec<String> {
    text.split(',')
        .map(str::trim)
        .filter(|word| !word.is_empty())
        .map(str::to_string)
        .collect()
}

pub(crate) fn show(app: &mut App, ui: &mut egui::Ui, needle: &str) -> bool {
    let palette = app.palette;
    let rows = [
        RowText::new(
            "Mix size",
            "How many songs Random mix and each genre mix queue from your server.",
        ),
        RowText::new(
            "Genre mixes",
            "Each button on Home plays random songs from every genre with one of its words as a whole word, ignoring case, spaces and punctuation: metal picks Heavy Metal but not Metalcore, and hip hop picks Hip-Hop. Start a word with - to leave genres out: rock, -metal skips Alternative Metal.",
        ),
    ];
    if !section_matches(needle, SECTION, &rows) {
        return false;
    }
    let mut mixes = app.settings.mixes.clone();
    section(ui, &palette, SECTION, |ui| {
        filtered_row(ui, &palette, needle, SECTION, &rows[0], |ui| {
            slider_value_style(ui.style_mut(), &palette);
            ui.add(
                egui::DragValue::new(&mut mixes.size)
                    .range(MixSettings::MIN_SIZE..=MixSettings::MAX_SIZE)
                    .speed(5)
                    .suffix(" songs"),
            );
        });
        filtered_row(ui, &palette, needle, SECTION, &rows[1], |ui| {
            if theme::soft_button(ui, &palette, None, "Restore defaults", false).clicked() {
                mixes.genres = MixSettings::default_genres();
            }
        });
        if !rows[1].matches(needle, SECTION) {
            return;
        }
        let mut remove = None;
        // Measured once: each row is laid out against the same width, so the
        // fields line up instead of growing with the rows before them.
        let gap = ui.spacing().item_spacing.x;
        let words_width =
            (ui.available_width() - NAME_WIDTH - 2.0 * FIELD_PADDING - 3.0 * gap - REMOVE_WIDTH)
                .max(160.0);
        for (at, mix) in mixes.genres.iter_mut().enumerate() {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                field(
                    ui,
                    app.locale,
                    &palette,
                    &mut mix.name,
                    "Name",
                    ("mix-name", at),
                    NAME_WIDTH - FIELD_PADDING,
                );
                let id = egui::Id::new(("mix-matches", at));
                // The typed text is kept while it means the same words, so
                // a trailing comma or space survives the next frame.
                let mut text = ui
                    .data(|data| data.get_temp::<String>(id))
                    .filter(|text| parse_matches(text) == mix.matches)
                    .unwrap_or_else(|| mix.matches.join(", "));
                field(
                    ui,
                    app.locale,
                    &palette,
                    &mut text,
                    "Genre words, separated by commas; -word leaves genres out",
                    ("mix-matches-field", at),
                    words_width,
                );
                mix.matches = parse_matches(&text);
                ui.data_mut(|data| data.insert_temp(id, text));
                let label = format!("Remove {}", mix.name);
                if theme::icon_button(
                    ui,
                    theme::Icon::Trash,
                    18.0,
                    palette.secondary,
                    palette.text,
                    &label,
                )
                .clicked()
                {
                    remove = Some(at);
                }
            });
        }
        if let Some(at) = remove {
            mixes.genres.remove(at);
        }
        ui.add_space(8.0);
        if theme::soft_button(
            ui,
            &palette,
            Some(theme::Icon::Plus),
            "Add genre mix",
            false,
        )
        .clicked()
        {
            mixes.genres.push(GenreMix::new("New mix", &[]));
        }
        if mixes.genres.iter().any(|mix| mix.matches.is_empty()) {
            theme::subtle(
                ui,
                &palette,
                "A mix without genre words matches nothing; Home leaves it out.",
            );
        }
    });
    if mixes != app.settings.mixes {
        app.settings.mixes = mixes;
        app.mark_settings_dirty();
    }
    true
}

fn field(
    ui: &mut egui::Ui,
    locale: crate::i18n::Locale,
    palette: &theme::Palette,
    text: &mut String,
    hint: &str,
    id: (&str, usize),
    width: f32,
) {
    Frame::new()
        .fill(palette.surface)
        .corner_radius(CornerRadius::same(6))
        .inner_margin(Margin::symmetric(10, 6))
        .show(ui, |ui| {
            widgets::text_edit(
                ui,
                locale,
                egui::TextEdit::singleline(text)
                    .id(egui::Id::new(id))
                    .font(theme::regular(14.0))
                    .frame(Frame::NONE)
                    .desired_width(width)
                    .hint_text(hint),
            );
        });
}

#[cfg(test)]
mod tests {
    use super::parse_matches;
    use crate::settings::{GenreMix, MixSettings};

    #[test]
    fn genre_mixes_are_added_removed_and_restored_from_settings() {
        use egui::accesskit::{Action as AccessibleAction, ActionRequest, NodeId, TreeId};
        let root = std::env::temp_dir().join(format!(
            "sonicfast-settings-mixes-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let mut settings = crate::settings::Settings::default();
        settings.mixes.genres = vec![GenreMix::new("Metal", &["metal"])];
        let mut app = crate::app::App::new(
            &crate::backend::Waker::default(),
            crate::paths::AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            settings,
            crate::app::AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        app.subsonic = true;
        let ctx = egui::Context::default();
        ctx.enable_accesskit();
        crate::theme::install(&ctx);
        let frame = |app: &mut crate::app::App, events| -> Vec<(NodeId, String)> {
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(1000.0, 6000.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    super::show(app, ui, "mix");
                },
            );
            output.textures_delta.clear();
            output
                .platform_output
                .accesskit_update
                .unwrap()
                .nodes
                .into_iter()
                .filter_map(|(id, node)| node.label().map(|l| (id, l.to_owned())))
                .collect()
        };
        let click = |labels: &[(NodeId, String)], name: &str| {
            let node = labels
                .iter()
                .find(|(_, l)| l == name)
                .unwrap_or_else(|| panic!("no {name} in {labels:?}"))
                .0;
            vec![egui::Event::AccessKitActionRequest(ActionRequest {
                target_tree: TreeId::ROOT,
                target_node: node,
                action: AccessibleAction::Click,
                data: None,
            })]
        };
        frame(&mut app, vec![]);
        let labels = frame(&mut app, vec![]);
        frame(&mut app, click(&labels, "Add genre mix"));
        assert_eq!(app.settings.mixes.genres.len(), 2);
        assert_eq!(app.settings.mixes.genres[1], GenreMix::new("New mix", &[]));

        let labels = frame(&mut app, vec![]);
        frame(&mut app, click(&labels, "Remove Metal"));
        assert_eq!(app.settings.mixes.genres, [GenreMix::new("New mix", &[])]);

        let labels = frame(&mut app, vec![]);
        frame(&mut app, click(&labels, "Restore defaults"));
        assert_eq!(app.settings.mixes.genres, MixSettings::default_genres());
        app.backend.shutdown();
    }

    #[test]
    fn genre_words_split_on_commas_and_drop_blanks() {
        assert_eq!(
            parse_matches(" metal, death metal ,, djent, "),
            ["metal", "death metal", "djent"]
        );
        assert!(parse_matches(" , ").is_empty());
    }
}
