//! Floating bubbles for favorite chats with unread messages.
//!
//! While the ZapFast window is behind other apps or minimized, a small card
//! stays above everything else with one row per favorite chat that has
//! unread messages: its picture, its name and how many messages wait. A click
//! on a row opens the chat; a right click hides that row until a new message
//! arrives there; dragging moves the card.
//!
//! The card is a child window of the main one, so it goes away with it: a
//! window closed to the tray takes it along. It is opaque and wider than a
//! single picture because Windows gives top-level windows a minimum width,
//! and the main window's surface has no alpha channel for a round window.
//! Wayland does not let an app place its windows, so there the compositor
//! decides where the card appears.

use crate::app::App;
use crate::model::AccountId;
use crate::theme;
use crate::ui::widgets;
use egui::{FontId, Pos2, Rect, Sense, Stroke, Vec2, ViewportBuilder, ViewportCommand};
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

/// Width of the card, in points: past Windows' minimum window width.
const WIDTH: f32 = 236.0;
/// Height of one row.
const ROW: f32 = 56.0;
/// Diameter of a row's picture.
const AVATAR: f32 = 40.0;
/// Room around the rows.
const PAD: f32 = 6.0;
/// The most rows shown at once; the rest wait for a free place.
const MAX: usize = 5;
/// Distance from the screen's right edge where the card first appears.
const EDGE: f32 = 24.0;

/// What the bubbles remember between frames.
#[derive(Default)]
pub struct State {
    /// Rows hidden with a right click, with the unread count they had: a
    /// higher count brings the row back.
    dismissed: HashMap<(AccountId, String), u32>,
    /// Whether the card is open.
    open: bool,
    /// Where the card opened, kept while it stays open so the builder
    /// never fights a drag.
    anchor: Option<Pos2>,
    /// Where the card was last seen, so it reopens there.
    last: Option<Pos2>,
}

/// One favorite chat with unread messages.
struct Bubble {
    account: AccountId,
    chat: String,
    name: String,
    unread: u32,
    picture: Option<PathBuf>,
    /// Shown with notification content off: no picture, and initials in a
    /// colour that does not come from the chat.
    private: bool,
}

/// What a click on the card asked for.
enum Picked {
    Open(AccountId, String),
    Dismiss(AccountId, String, u32),
}

/// Shows or closes the card for this frame. Call once per frame from the
/// main window's logic, which runs even while it is minimized.
pub fn show(app: &mut App, ctx: &egui::Context) {
    let bubbles = collect(app, ctx);
    if bubbles.is_empty() {
        // A viewport not shown in a frame is closed by egui.
        app.favorite_bubbles.open = false;
        app.favorite_bubbles.anchor = None;
        return;
    }
    if !app.favorite_bubbles.open {
        app.favorite_bubbles.open = true;
        app.favorite_bubbles.anchor = app.favorite_bubbles.last.or_else(|| default_position(ctx));
    }

    let size = Vec2::new(WIDTH, bubbles.len() as f32 * ROW + 2.0 * PAD);
    let mut builder = ViewportBuilder::default()
        .with_title("ZapFast")
        .with_inner_size(size)
        .with_min_inner_size(size)
        .with_max_inner_size(size)
        .with_resizable(false)
        .with_decorations(false)
        .with_always_on_top()
        .with_taskbar(false)
        .with_active(false);
    if let Some(anchor) = app.favorite_bubbles.anchor {
        builder = builder.with_position(anchor);
    }

    let palette = app.palette;
    let locale = app.locale;
    let mut picked = None;
    let mut seen_at = None;
    ctx.show_viewport_immediate(
        egui::ViewportId::from_hash_of("zapfast-favorite-bubbles"),
        builder,
        |ui, _class| {
            seen_at = ui
                .ctx()
                .input(|input| input.viewport().outer_rect)
                .map(|rect| rect.min);
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE)
                .show(ui, |ui| {
                    let card = ui.max_rect();
                    ui.painter().rect_filled(card, 0.0, palette.panel);
                    ui.painter().rect_stroke(
                        card,
                        0.0,
                        Stroke::new(1.0, palette.outline),
                        egui::StrokeKind::Inside,
                    );
                    // Between and around the rows, the card itself drags.
                    let background = ui.interact(
                        card,
                        egui::Id::unique("zapfast-bubbles-card"),
                        Sense::drag(),
                    );
                    if background.drag_started() {
                        ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                    }

                    let mut top = card.min + Vec2::splat(PAD);
                    for bubble in &bubbles {
                        let rect =
                            Rect::from_min_size(top, Vec2::new(card.width() - 2.0 * PAD, ROW));
                        top.y += ROW;
                        let label = crate::i18n::gettext(
                            locale,
                            "{name}: unread messages. Click to open, right-click to hide.",
                        )
                        .replace("{name}", &bubble.name);
                        let response = ui.interact(
                            rect,
                            egui::Id::unique(("zapfast-bubble", &bubble.account.0, &bubble.chat)),
                            Sense::click_and_drag(),
                        );
                        response.widget_info(|| {
                            egui::WidgetInfo::labeled(egui::Role::Button, true, &label)
                        });
                        paint(ui, &palette, locale, rect, bubble, response.hovered());
                        if response.drag_started() {
                            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
                        } else if response.clicked() {
                            picked =
                                Some(Picked::Open(bubble.account.clone(), bubble.chat.clone()));
                        } else if response.secondary_clicked() {
                            picked = Some(Picked::Dismiss(
                                bubble.account.clone(),
                                bubble.chat.clone(),
                                bubble.unread,
                            ));
                        }
                    }
                });
        },
    );
    if seen_at.is_some() {
        app.favorite_bubbles.last = seen_at;
    }
    match picked {
        Some(Picked::Open(account, chat)) => {
            // The card never shows behind the app lock, so the chat opens
            // as a clicked notification's does once unlocked.
            app.actions.extend([
                crate::model::Action::SwitchAccount(account),
                crate::model::Action::OpenChat(chat),
                crate::model::Action::ShowWindow,
            ]);
            ctx.request_repaint();
        }
        Some(Picked::Dismiss(account, chat, unread)) => {
            app.favorite_bubbles
                .dismissed
                .insert((account, chat), unread);
            ctx.request_repaint();
        }
        None => {}
    }
}

/// The favorite chats that get a row now, most recent first. None while
/// the setting is off, the app is locked, or the window is in front.
fn collect(app: &mut App, ctx: &egui::Context) -> Vec<Bubble> {
    if !app.settings.favorite_bubbles || app.app_lock.is_locked() {
        return Vec::new();
    }
    let focused = ctx.input(|input| input.viewport().focused) == Some(true);
    let minimized = ctx.input(|input| input.viewport().minimized) == Some(true);
    if focused && !minimized {
        return Vec::new();
    }

    let now = crate::util::now();
    let mut found: Vec<(i64, AccountId, String, String, u32)> = Vec::new();
    for account in &app.accounts {
        if !account.settings.notifications {
            continue;
        }
        for chat in &account.chats {
            if !gets_bubble(chat, now) {
                continue;
            }
            found.push((
                chat.last_activity,
                account.id.clone(),
                chat.id.clone(),
                chat.name.clone(),
                chat.unread,
            ));
        }
    }

    // Forget dismissals for chats read since: their next message shows again.
    app.favorite_bubbles.dismissed.retain(|(account, chat), _| {
        found
            .iter()
            .any(|(_, a, c, _, _)| a == account && c == chat)
    });
    found.retain(|(_, account, chat, _, unread)| {
        app.favorite_bubbles
            .dismissed
            .get(&(account.clone(), chat.clone()))
            .is_none_or(|hidden_at| unread > hidden_at)
    });
    found.sort_by_key(|a| std::cmp::Reverse(a.0));
    found.truncate(MAX);

    // With notification content off, nothing on screen says who wrote.
    if !app.settings.notification_content {
        return found
            .into_iter()
            .next()
            .map(|(_, account, chat, _, unread)| Bubble {
                account,
                chat,
                name: crate::i18n::gettext(app.locale, "New message").into_owned(),
                unread,
                picture: None,
                private: true,
            })
            .into_iter()
            .collect();
    }

    found
        .into_iter()
        .map(|(_, account_id, chat, name, unread)| {
            let picture = app
                .accounts
                .iter_mut()
                .find(|account| account.id == account_id)
                .and_then(|account| {
                    account.avatar(&chat).or_else(|| {
                        let path = account.dirs.avatar_file(&chat, false);
                        path.metadata()
                            .is_ok_and(|metadata| metadata.len() > 0)
                            .then_some(path)
                    })
                });
            Bubble {
                account: account_id,
                chat,
                name,
                unread,
                picture,
                private: false,
            }
        })
        .collect()
}

/// Whether a chat gets a row: a favorite with unread messages that is not
/// archived, locked, muted or a channel.
fn gets_bubble(chat: &crate::model::Chat, now: i64) -> bool {
    chat.favorite
        && !chat.archived
        && !chat.locked
        && !chat.is_channel()
        && !chat.muted(now)
        && chat.looks_unread()
}

/// Near the top right of the screen the main window is on, where a chat
/// bubble usually sits.
fn default_position(ctx: &egui::Context) -> Option<Pos2> {
    let monitor = ctx.input(|input| input.viewport().monitor_size)?;
    Some(Pos2::new(monitor.x - WIDTH - EDGE, monitor.y * 0.2))
}

/// One row: the picture with a dot, the name, and how many messages wait.
fn paint(
    ui: &egui::Ui,
    palette: &theme::Palette,
    locale: crate::i18n::Locale,
    rect: Rect,
    bubble: &Bubble,
    hovered: bool,
) {
    let painter = ui.painter();
    if hovered {
        painter.rect_filled(rect, 8.0, palette.surface_hover);
    }
    let avatar = Rect::from_center_size(
        Pos2::new(rect.left() + 6.0 + AVATAR / 2.0, rect.center().y),
        Vec2::splat(AVATAR),
    );
    widgets::paint_avatar(
        ui,
        palette,
        avatar,
        &bubble.name,
        if bubble.private {
            "zapfast"
        } else {
            &bubble.chat
        },
        bubble.picture.as_deref(),
    );
    // The unread dot on the picture, as a chat bubble on a phone has.
    let dot = avatar.right_top() + Vec2::new(-5.0, 5.0);
    painter.circle_filled(dot, 6.0, palette.accent);
    painter.circle_stroke(dot, 6.0, Stroke::new(2.0, palette.panel));

    let text_left = avatar.right() + 10.0;
    let text_width = (rect.right() - 6.0 - text_left).max(10.0);
    let name = one_line(
        painter,
        &bubble.name,
        theme::medium(14.0),
        palette.text,
        text_width,
    );
    let detail = if bubble.unread == 0 {
        String::new()
    } else {
        crate::i18n::ngettext(
            locale,
            "{} unread message",
            "{} unread messages",
            bubble.unread,
        )
        .replace("{}", &bubble.unread.to_string())
    };
    let detail = one_line(
        painter,
        &detail,
        theme::regular(12.0),
        palette.accent,
        text_width,
    );
    let block = name.size().y + 2.0 + detail.size().y;
    let name_top = rect.center().y - block / 2.0;
    let detail_top = name_top + name.size().y + 2.0;
    painter.galley(Pos2::new(text_left, name_top), name, palette.text);
    painter.galley(Pos2::new(text_left, detail_top), detail, palette.accent);
}

/// `text` on one line no wider than `width`, ending in "…" when cut.
fn one_line(
    painter: &egui::Painter,
    text: &str,
    font: FontId,
    color: egui::Color32,
    width: f32,
) -> Arc<egui::Galley> {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    painter.layout_job(job)
}

#[cfg(test)]
mod tests {
    use super::gets_bubble;
    use crate::model::Chat;

    fn favorite_with_unread() -> Chat {
        let mut chat = Chat::new("1@s.whatsapp.net".into(), "Ada".into());
        chat.favorite = true;
        chat.unread = 2;
        chat
    }

    #[test]
    fn a_favorite_with_unread_messages_gets_a_bubble() {
        assert!(gets_bubble(&favorite_with_unread(), 0));
        let mut marked = favorite_with_unread();
        marked.unread = 0;
        marked.marked_unread = true;
        assert!(gets_bubble(&marked, 0));
    }

    #[test]
    fn read_quiet_or_hidden_chats_get_none() {
        let mut read = favorite_with_unread();
        read.unread = 0;
        assert!(!gets_bubble(&read, 0));

        let mut not_favorite = favorite_with_unread();
        not_favorite.favorite = false;
        assert!(!gets_bubble(&not_favorite, 0));

        let mut archived = favorite_with_unread();
        archived.archived = true;
        assert!(!gets_bubble(&archived, 0));

        let mut locked = favorite_with_unread();
        locked.locked = true;
        assert!(!gets_bubble(&locked, 0));

        let mut muted = favorite_with_unread();
        muted.muted_until = Some(0);
        assert!(!gets_bubble(&muted, 0));
    }
}
