//! Den sammenfoldede visning: en lille bjælke med tid og ikonknapper, som en
//! mini-afspiller, plus en projektvælger der folder sig ud fra bjælken.
//!
//! Vinduet skifter størrelse efter hvad der skal vises (`WindowLayout`). Står
//! vinduet i den nederste halvdel af skærmen, vokser det opad, så vælgeren og
//! dialoger ikke havner uden for skærmen.

use super::*;
use crate::shortcuts::Action;

/// Hvad vinduet viser og dermed hvor stort det er.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum WindowLayout {
    /// Det fulde program.
    Normal,
    /// Kun bjælken.
    Bar,
    /// Bjælken med projektvælgeren under.
    Picker,
}

/// Projektvælgeren, der åbnes med 🔀 i bjælken (eller Ctrl+K).
#[derive(Default)]
pub(super) struct ProjectPicker {
    search: String,
    new_customer: String,
    new_project: String,
    /// Nyt projekt under en kunde i søgeresultatet, som i projektlisten.
    new_for: HashMap<Id, String>,
    focused: bool,
    /// Flyt den kørende tidstagning i stedet for at starte en ny (issue #10).
    moving: bool,
    /// Ved flytning: flyt kun tiden fra dette tidspunkt (del op); `None` er det hele.
    from: Option<DateTime<Local>>,
    /// Start tiden fra dette tidspunkt i stedet for nu ("Glemt at starte tiden?").
    start_from: Option<DateTime<Local>>,
}

impl ProjectPicker {
    pub(super) fn moving() -> Self {
        Self { moving: true, ..Default::default() }
    }

    /// Flyt kun tiden fra `from` (skyderen trukket et stykke ind).
    #[cfg(debug_assertions)]
    pub(super) fn moving_from(from: DateTime<Local>) -> Self {
        Self { moving: true, from: Some(from), ..Default::default() }
    }

    pub(super) fn starting_from(from: DateTime<Local>) -> Self {
        Self { start_from: Some(from), ..Default::default() }
    }
}

/// En flytning af vinduet, som rettes til, hvis vinduesmanageren lægger
/// titellinjen oveni (se `restore_window_position`).
pub(super) struct PendingMove {
    target: Pos2,
    /// Om vinduet har titellinje; afgør hvilken justering der læres.
    decorated: bool,
    request: Pos2,
    at: Instant,
    tries: u8,
}

/// Rammen om vinduets indhold: titellinje og kanter. `min` er venstre/top,
/// `max` højre/bund.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct FrameInsets {
    min: Vec2,
    max: Vec2,
}

impl FrameInsets {
    fn between(outer: egui::Rect, inner: egui::Rect) -> Self {
        Self { min: (inner.min - outer.min).max(Vec2::ZERO), max: (outer.max - inner.max).max(Vec2::ZERO) }
    }

    fn is_zero(&self) -> bool {
        self.min == Vec2::ZERO && self.max == Vec2::ZERO
    }
}

const BAR_SIZE: Vec2 = Vec2::new(400.0, 38.0);
/// Den lodrette bjælke: den vandrette drejet 90°.
const VERTICAL_BAR_SIZE: Vec2 = Vec2::new(38.0, 400.0);
const PICKER_HEIGHT: f32 = 420.0;
const NORMAL_SIZE: Vec2 = Vec2::new(320.0, 520.0);
const NORMAL_MIN_SIZE: Vec2 = Vec2::new(260.0, 300.0);
/// Smallere end dette kan det fulde vindue ikke tegnes; se `ui`.
pub(super) const NORMAL_MIN_WIDTH: f32 = 200.0;

impl KronoLogApp {
    /// Hvilken visning der skal bruges lige nu. Dialoger kræver plads, så
    /// vinduet folder sig midlertidigt helt ud, mens de er åbne.
    pub(super) fn wanted_layout(&self) -> WindowLayout {
        if !self.data.compact {
            return WindowLayout::Normal;
        }
        if self.dialog_open() || self.settings_open {
            WindowLayout::Normal
        } else if self.picker.is_some() {
            WindowLayout::Picker
        } else {
            WindowLayout::Bar
        }
    }

    /// Giver vinduet den størrelse visningen kræver. Vinduet vokser opad, hvis
    /// det står i den nederste halvdel af skærmen, og holdes inden for skærmen.
    pub(super) fn apply_layout(&mut self, ctx: &egui::Context, frame: &eframe::Frame, layout: WindowLayout) {
        let Some(inner) = ctx.input(|i| i.viewport().inner_rect) else { return };
        // Husk den fulde størrelse, men kun når vinduet har nået at få den. Var
        // det kun foldet ud et øjeblik (en dialog, der lukkede med det samme),
        // har vinduet stadig bjælkens størrelse, og den må ikke gemmes (#25).
        let settled = self.layout_changed_at.elapsed() > StdDuration::from_secs(1);
        if self.layout == WindowLayout::Normal
            && layout != WindowLayout::Normal
            && settled
            && inner.width() >= NORMAL_MIN_SIZE.x
            && inner.height() >= NORMAL_MIN_SIZE.y
        {
            self.data.normal_size = Some(inner.size().into());
        }
        if layout != self.layout {
            self.layout_changed_at = Instant::now();
        }
        let (size, min_size) = match layout {
            WindowLayout::Normal => (self.data.normal_size.map_or(NORMAL_SIZE, Vec2::from), NORMAL_MIN_SIZE),
            WindowLayout::Bar if self.data.bar_vertical => (VERTICAL_BAR_SIZE, Vec2::new(VERTICAL_BAR_SIZE.x, 240.0)),
            WindowLayout::Bar => (BAR_SIZE, Vec2::new(240.0, BAR_SIZE.y)),
            WindowLayout::Picker => (Vec2::new(BAR_SIZE.x, PICKER_HEIGHT), Vec2::new(240.0, 200.0)),
        };
        // Rammen (titellinje og kanter) før og efter. Windows beholder vinduets
        // ydre størrelse og placering, når titellinjen fjernes eller tilføjes, så
        // indholdet vokser og flytter sig med titellinjens højde (#31, #32). På
        // X11 kender winit ikke rammen (ydre = indre), og så er den 0 begge veje.
        let outer = ctx.input(|i| i.viewport().outer_rect).unwrap_or(inner);
        let old_frame = FrameInsets::between(outer, inner);
        if self.layout == WindowLayout::Normal && !old_frame.is_zero() {
            self.decorated_frame = old_frame;
        }
        let decorated = layout == WindowLayout::Normal;
        let new_frame = if decorated { self.decorated_frame } else { FrameInsets::default() };
        // Bjælken har ingen titellinje (den lodrette er for smal til en, og den
        // vandrette ser pænere ud uden, #23); den flyttes ved at trække i den.
        // Titellinjen skiftes først, så størrelsen bagefter gælder indholdet uden
        // (ellers blev bjælken titellinjens højde for høj på Windows).
        ctx.send_viewport_cmd(egui::ViewportCommand::Decorations(decorated));
        self.scale_guard.reset();
        ctx.send_viewport_cmd(egui::ViewportCommand::MinInnerSize(min_size));
        ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));

        // Placeringen regnes på vinduets ydre kant: den står fast, medmindre
        // vinduet skal vokse opad eller mod venstre.
        let outer_size = size + new_frame.min + new_frame.max;
        let mut outer_min = outer.min;
        // Første gang ved opstart står vinduet allerede, hvor det blev gemt; dets
        // midlertidige størrelse (minimum 300 px høj) må ikke flytte det.
        if self.layout_applied
            && let Some(screen) = current_screen(ctx, frame)
        {
            let in_lower_half = inner.center().y > screen.center().y;
            let in_right_half = inner.center().x > screen.center().x;
            let (anchor_bottom, anchor_right) = match (self.layout, layout) {
                // Bjælken folder sig ud (eller drejes): vælg kanter efter hvor
                // bjælken står, og husk dem.
                (WindowLayout::Bar, _) => {
                    (*self.bar_anchor_bottom.insert(in_lower_half), *self.bar_anchor_right.insert(in_right_half))
                }
                // Tilbage til bjælken: samme kanter som da den foldede sig ud.
                (_, WindowLayout::Bar) => (
                    self.bar_anchor_bottom.unwrap_or(in_lower_half),
                    self.bar_anchor_right.unwrap_or(in_right_half),
                ),
                _ => (in_lower_half, in_right_half),
            };
            if anchor_bottom {
                outer_min.y = outer.max.y - outer_size.y;
            }
            // Den lodrette bjælke står typisk i højre side: hold den ved kanten.
            if self.data.bar_vertical && anchor_right {
                outer_min.x = outer.max.x - outer_size.x;
            }
            outer_min.x = outer_min.x.clamp(screen.min.x, (screen.max.x - outer_size.x).max(screen.min.x));
            outer_min.y = outer_min.y.clamp(screen.min.y, (screen.max.y - outer_size.y).max(screen.min.y));
        }
        if (outer_min - outer.min).length() > 1.0 {
            self.move_outer_to(ctx, outer_min, outer_min + new_frame.min, decorated);
        }
        self.layout = layout;
        self.layout_applied = true;
        self.applied_vertical = self.data.bar_vertical;
        self.save();
    }

    /// Holder øje med, om den lodrette bjælke står i venstre side af skærmen,
    /// så teksten kan vende den rigtige vej (#20). Følger med, mens den trækkes.
    pub(super) fn update_bar_side(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        if self.layout != WindowLayout::Bar || !self.data.bar_vertical {
            return;
        }
        let Some(inner) = ctx.input(|i| i.viewport().inner_rect) else { return };
        if let Some(screen) = current_screen(ctx, frame) {
            self.bar_on_left = inner.center().x < screen.center().x;
        }
    }

    /// Flytter vinduets ydre hjørne til `outer_min`; indholdet skal så starte ved
    /// `target` (skærmpunkter), hvilket tjekkes bagefter.
    fn move_outer_to(&mut self, ctx: &egui::Context, outer_min: Pos2, target: Pos2, decorated: bool) {
        let request = outer_min + self.move_correction[usize::from(decorated)];
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(request));
        self.pending_move = Some(PendingMove { target, decorated, request, at: Instant::now(), tries: 0 });
        ctx.request_repaint_after(StdDuration::from_millis(150));
    }

    /// Giver vinduet sin størrelse igen, hvis den voksede, da det blev trukket
    /// mellem skærme med forskellig skalering (#43, se `scale_guard`).
    pub(super) fn keep_size_across_scales(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        super::scale_guard::use_suggested_rect_on_scale_change(frame);
        let (ppp, inner, minimized) =
            ctx.input(|i| (i.viewport().native_pixels_per_point, i.viewport().inner_rect, i.viewport().minimized));
        let (Some(ppp), Some(inner)) = (ppp, inner) else { return };
        if minimized == Some(true) {
            return;
        }
        let now = Instant::now();
        if let Some(size) = self.scale_guard.observe(now, ppp, inner) {
            ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(size));
        }
        if self.scale_guard.busy(now) {
            ctx.request_repaint_after(StdDuration::from_millis(100));
        }
    }

    /// Retter en flytning til, hvis vinduet ikke landede, hvor det skulle.
    pub(super) fn handle_pending_move(&mut self, ctx: &egui::Context) {
        let Some(pending) = &mut self.pending_move else { return };
        let wait = StdDuration::from_millis(150);
        if pending.at.elapsed() < wait {
            ctx.request_repaint_after(wait);
            return;
        }
        let (inner, outer) = ctx.input(|i| (i.viewport().inner_rect, i.viewport().outer_rect));
        let Some(inner) = inner else { return };
        let off = pending.target - inner.min;
        if off.length() <= 1.0 || pending.tries >= 3 {
            self.pending_move = None;
            return;
        }
        pending.request += off;
        pending.tries += 1;
        // Husk afvigelsen, så næste flytning lander rigtigt i første forsøg. Kun
        // når winit ikke kender rammen (X11/KWin lægger titellinjen oveni); på
        // Windows er rammen kendt, og en afvigelse skyldes et forkert skøn over
        // titellinjen, som ikke skal gentages ved næste flytning.
        if outer.is_none_or(|outer| outer == inner) {
            self.move_correction[usize::from(pending.decorated)] += off;
        }
        pending.at = Instant::now();
        ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(pending.request));
        ctx.request_repaint_after(wait);
    }

    /// Bjælken: status, tid, projekt og små ikonknapper, vandret eller lodret.
    pub(super) fn compact_bar(&mut self, ui: &mut egui::Ui, vertical: bool) {
        let active = self.data.active.as_ref();
        let running = active.is_some();
        let on_call = active.is_some_and(|a| a.project_id.is_none());
        let on_pause = active.is_some_and(|a| a.is_note(NOTE_PAUSE));
        let (color, time, label) = match active {
            None => (ui.visuals().weak_text_color(), "0:00:00".to_owned(), tr!("common.no_timer")),
            Some(a) => {
                let color = if on_pause {
                    Color32::from_rgb(240, 170, 60)
                } else if on_call {
                    Color32::from_rgb(170, 120, 230)
                } else {
                    ACCENT
                };
                let label = match a.project_id {
                    Some(id) => self.data.project_label(id),
                    None => tr!("common.phone_call"),
                };
                (color, format_duration(a.elapsed()), label)
            }
        };
        // Prikken blinker i takt med systembakken, mens tiden kører (ikke under pause).
        let dot_color = if running && !on_pause && !self.blink_on() { color.gamma_multiply(0.2) } else { color };
        let resume = self.data.resume_project().map(|id| self.data.project_label(id));
        let pause_hover = match &resume {
            Some(label) if on_pause => tr!("bar.resume_on", project = label),
            _ if on_pause => tr!("bar.end_break"),
            _ => tr!("bar.break"),
        };
        let call_hover = match &resume {
            Some(label) if on_call => tr!("bar.end_call_resume", project = label),
            _ if on_call => tr!("bar.end_call"),
            _ => tr!("bar.phone"),
        };

        let hint = |action| self.shortcut_hint(action);
        let update_hint = match self.updater.available() {
            Some(release) => tr!("update.bar_hint", version = release.version),
            None => String::new(),
        };
        let buttons = [
            (BarButton::Fold, "🗖", format!("{}{}", tr!("bar.expand"), hint(Action::Fold)), true, false),
            (BarButton::Stop, "⏹", format!("{}{}", tr!("bar.stop"), hint(Action::Stop)), running, false),
            (BarButton::Pause, if on_pause { "▶" } else { "☕" }, format!("{pause_hover}{}", hint(Action::Pause)), true, on_pause),
            (BarButton::Breathing, "💨", tr!("breathing.window_title"), true, false),
            (BarButton::Call, "📞", format!("{call_hover}{}", hint(Action::Call)), true, on_call),
            (BarButton::Switch, "🔀", format!("{}{}", tr!("bar.switch_project"), hint(Action::SwitchProject)), true, false),
            // Ny version: ses også af dem, der altid har bjælken fremme (banneret
            // står kun i det fulde vindue). Fremhævet, så den bliver set.
            (BarButton::Update, "⬆", update_hint, true, true),
        ];
        let show_breathing = on_pause && self.breathing.is_none();
        let show_update = self.updater.available().is_some();
        let shown = buttons.iter().filter(|b| match b.0 {
            BarButton::Breathing => show_breathing,
            BarButton::Update => show_update,
            _ => true,
        });
        // Teksten læses oppefra og ned i højre side af skærmen, nedefra og op i venstre (#20).
        let upward = self.bar_on_left;
        // Hele bjælken er et håndtag: træk hvor som helst (undtagen på
        // knapperne) for at flytte vinduet. Titellinjen er lille, især på den
        // lodrette bjælke. Fladen lægges først, så knapperne ligger ovenpå.
        let handle = ui.interact(ui.max_rect(), egui::Id::unique("bar_drag"), egui::Sense::drag());
        let mut button_rects = Vec::new();
        let mut clicked = None;
        let mut open_picker = false;
        if vertical {
            // Den vandrette bjælke drejet 90°: prik og tid øverst, projektnavnet
            // læses oppefra og ned, og knapperne står nederst (#19).
            ui.vertical_centered(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 5.0, dot_color);
                let strong = ui.visuals().strong_text_color();
                rotated_text(ui, &time, egui::FontId::monospace(15.0), strong, f32::INFINITY, false, upward);
                ui.add_space(4.0);
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Center), |ui| {
                    for (button, icon, hover, enabled, selected) in shown {
                        let response = icon_button(ui, icon, hover, *enabled, *selected);
                        button_rects.push(response.rect);
                        if response.clicked() {
                            clicked = Some(*button);
                        }
                    }
                    // Projektnavnet fylder resten. Et klik på det gør ingenting, så
                    // man kan trække i vinduet dér (#22).
                    let room = (ui.available_height() - 6.0).max(0.0);
                    let weak = ui.visuals().weak_text_color();
                    rotated_text(ui, &label, egui::FontId::proportional(14.0), weak, room, true, upward).on_hover_text(&label);
                });
            });
        } else {
            ui.horizontal_centered(|ui| {
                let (dot, _) = ui.allocate_exact_size(Vec2::splat(10.0), egui::Sense::hover());
                ui.painter().circle_filled(dot.center(), 5.0, dot_color);
                // Tekst, der kan markeres, tager trækket fra håndtaget; slå det fra,
                // så den vandrette bjælke kan trækkes overalt som den lodrette.
                ui.add(egui::Label::new(RichText::new(&time).monospace().size(15.0).strong()).selectable(false));

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    for (button, icon, hover, enabled, selected) in shown {
                        let response = icon_button(ui, icon, hover, *enabled, *selected);
                        button_rects.push(response.rect);
                        if response.clicked() {
                            clicked = Some(*button);
                        }
                    }
                    // Projektnavnet fylder resten; man kan trække i vinduet dér (#22).
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(RichText::new(&label).weak()).truncate().selectable(false))
                            .on_hover_text(&label);
                    });
                });
            });
        }

        // Flyt først, når musen er trukket et stykke med knappen nede, og aldrig
        // fra en knap: ellers tager vinduesmanageren musen, før et klik på en
        // knap er nået igennem.
        // Efter et træk ser vi ikke altid, at knappen slippes (vinduesmanageren
        // har musen), så et nyt tryk starter forfra.
        if ui.input(|i| i.pointer.any_pressed()) {
            self.bar_drag_sent = false;
        }
        if handle.dragged() {
            let (origin, now) = ui.input(|i| (i.pointer.press_origin(), i.pointer.interact_pos()));
            if let (Some(origin), Some(now)) = (origin, now)
                && !self.bar_drag_sent
                && origin.distance(now) > 4.0
                && !button_rects.iter().any(|r| r.contains(origin))
            {
                ui.ctx().send_viewport_cmd(egui::ViewportCommand::StartDrag);
                self.bar_drag_sent = true;
            }
        } else {
            self.bar_drag_sent = false;
        }

        match clicked {
            Some(BarButton::Fold) => self.data.compact = false,
            Some(BarButton::Stop) => self.data.stop(),
            Some(BarButton::Pause) => self.data.toggle_pause(),
            Some(BarButton::Breathing) => self.start_breathing(),
            Some(BarButton::Call) => self.data.toggle_call(),
            Some(BarButton::Switch) => open_picker = true,
            // Fold ud til banneret med "Opdatér nu", også hvis det var lukket.
            Some(BarButton::Update) => {
                self.updater.show_again();
                self.data.compact = false;
            }
            None => {}
        }
        if clicked.is_some() {
            self.save();
        }
        if open_picker {
            self.picker = match self.picker {
                Some(_) => None,
                None => Some(ProjectPicker::default()),
            };
        }
    }

    /// Vælg et projekt at starte tid på, eller opret et nyt. Enter starter det
    /// eneste søgeresultat (eller opretter det nye projekt), Esc lukker.
    pub(super) fn project_picker(&mut self, ui: &mut egui::Ui) {
        let Some(mut picker) = self.picker.take() else { return };
        let active_project = self.data.active.as_ref().and_then(|a| a.project_id);
        let mut chosen = None;
        let mut create = false;
        let mut close = false;

        ui.horizontal(|ui| {
            let title = match picker.start_from {
                _ if picker.moving => tr!("picker.move_title"),
                Some(from) => tr!("picker.start_from_title", time = from.format("%H:%M")),
                None => tr!("picker.title"),
            };
            ui.label(RichText::new(title).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                close |= ui.small_button("×").on_hover_text(tr!("picker.close")).clicked();
            });
        });
        // Flyt kun den sidste del af tiden, hvis man glemte at skifte projekt
        // undervejs; helt til venstre flyttes det hele som før.
        if picker.moving
            && let Some(active) = &self.data.active
        {
            let start = active.start;
            let mut at = picker.from.unwrap_or(start);
            if crate::entry_editor::split_slider(ui, start, Local::now(), &mut at) {
                picker.from = Some(at);
            }
            let whole = at <= start + Duration::seconds(59);
            // Hvor tiden før delingen ender: der, den kom fra. Et opkald har intet
            // projekt, men måske et mål; ellers venter den del i opkaldsvinduet.
            let call = active.is_call();
            let from = match active.project_id {
                Some(id) => self.data.project_label(id),
                None => self.target_label(&active.target).unwrap_or_else(|| tr!("picker.split_call_window")),
            };
            if !whole {
                // Navnene under hver side af skyderen, i hver sin farve.
                ui.columns(2, |cols| {
                    cols[0].add(
                        egui::Label::new(
                            RichText::new(format!("◀ {from}")).color(crate::entry_editor::SPLIT_BEFORE).strong(),
                        )
                        .truncate(),
                    );
                    // `Align::Min`: med `Center` blev teksten centreret lodret i al
                    // den resterende højde og skubbede listen ud af vinduet.
                    cols[1].with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                        ui.add(
                            egui::Label::new(
                                RichText::new(format!("{} ▶", tr!("picker.split_new")))
                                    .color(crate::entry_editor::SPLIT_AFTER)
                                    .strong(),
                            )
                            .truncate(),
                        );
                    });
                });
            }
            let time = at.format("%H:%M").to_string();
            let hint = match (whole, call) {
                (true, false) => tr!("picker.move_all"),
                (true, true) => tr!("picker.move_all_call"),
                (false, false) => tr!("picker.move_from", time = time, from = from),
                (false, true) => tr!("picker.move_from_call", time = time, from = from),
            };
            ui.add(egui::Label::new(RichText::new(hint).weak().small()).wrap());
            ui.separator();
        }
        let response = ui.add(
            egui::TextEdit::singleline(&mut picker.search)
                .hint_text(tr!("common.search_hint"))
                .desired_width(f32::INFINITY),
        );
        if !picker.focused {
            response.request_focus();
            picker.focused = true;
        }

        let mut matches = Vec::new();
        let mut new_for: Option<(String, String)> = None;
        let mut typing_new = false;
        let complete = !picker.new_customer.trim().is_empty() && !picker.new_project.trim().is_empty();
        // "Nyt projekt" nederst; søgeresultaterne fylder pladsen ovenover.
        ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
            ui.horizontal(|ui| {
                let width = (ui.available_width() - 90.0) / 2.0;
                ui.add(egui::TextEdit::singleline(&mut picker.new_customer).hint_text(tr!("common.customer")).desired_width(width));
                ui.add(egui::TextEdit::singleline(&mut picker.new_project).hint_text(tr!("common.project")).desired_width(width));
                create |= ui.add_enabled(complete, egui::Button::new(tr!("picker.create"))).on_hover_text(tr!("picker.create_hint")).clicked();
            });
            ui.label(RichText::new(tr!("picker.new_project")).weak().small());
            ui.separator();

            ui.with_layout(egui::Layout::top_down(egui::Align::Min), |ui| {
                egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    // Favoritterne øverst, når der ikke søges.
                    let favorites = self.data.favorites();
                    if picker.search.trim().is_empty() && !favorites.is_empty() {
                        ui.label(RichText::new(tr!("favorites.title")).strong());
                        for project in favorites {
                            let is_active = active_project == Some(project.id);
                            let name = self.data.project_label(project.id);
                            let text = if is_active { format!("   ▶ {name}") } else { format!("   {name}") };
                            if ui.selectable_label(is_active, text).clicked() && !is_active {
                                chosen = Some(project.id);
                            }
                        }
                        ui.add_space(4.0);
                    }
                    for customer in self.data.visible_customers() {
                        let Some(projects) = matching_projects(&self.data, customer, &picker.search) else {
                            continue;
                        };
                        if projects.is_empty() {
                            continue;
                        }
                        ui.label(RichText::new(&customer.name).strong());
                        for project in projects {
                            matches.push(project.id);
                            let is_active = active_project == Some(project.id);
                            let text =
                                if is_active { format!("   ▶ {}", project.name) } else { format!("   {}", project.name) };
                            if ui.selectable_label(is_active, text).clicked() && !is_active {
                                chosen = Some(project.id);
                            }
                        }
                        // Under søgning: en linje til et nyt projekt hos kunden.
                        if !picker.search.trim().is_empty() {
                            ui.horizontal(|ui| {
                                ui.add_space(12.0);
                                let text = picker.new_for.entry(customer.id).or_default();
                                let response = ui.add(
                                    egui::TextEdit::singleline(text)
                                        .hint_text(tr!("list.new_project"))
                                        .desired_width(ui.available_width() - 30.0),
                                );
                                let enter = response.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
                                typing_new |= response.has_focus() || response.lost_focus();
                                if (ui.button("+").clicked() || enter) && !text.trim().is_empty() {
                                    new_for = Some((customer.name.clone(), text.trim().to_owned()));
                                }
                            });
                        }
                    }
                    if matches.is_empty() {
                        ui.label(RichText::new(tr!("picker.no_match")).weak());
                    }
                });
            });
        });

        if let Some((customer, project)) = new_for {
            // Findes projektet allerede hos kunden, genbruges det.
            chosen = self.data.resolve_target(&CallTarget { customer, project, ..Default::default() });
        } else if !typing_new && ui.input(|i| i.key_pressed(egui::Key::Enter)) {
            if !picker.search.trim().is_empty() && matches.len() == 1 && active_project != Some(matches[0]) {
                chosen = Some(matches[0]);
            } else if complete {
                create = true;
            }
        }
        close |= ui.input(|i| i.key_pressed(egui::Key::Escape));

        if create && chosen.is_none() {
            let target = CallTarget {
                customer: picker.new_customer.clone(),
                project: picker.new_project.clone(),
                ..Default::default()
            };
            chosen = self.data.resolve_target(&target);
        }
        if let Some(id) = chosen {
            if picker.moving {
                match picker.from {
                    Some(at) => self.data.split_active(at, id),
                    None => self.data.move_active(id),
                }
            } else if let Some(from) = picker.start_from {
                self.data.start_from(id, from);
            } else {
                self.data.start(id);
            }
            self.save();
            close = true;
        }
        if !close {
            self.picker = Some(picker);
        }
    }
}

/// Knapperne i bjælken.
#[derive(Clone, Copy, PartialEq)]
enum BarButton {
    Fold,
    Stop,
    Pause,
    Breathing,
    Call,
    Switch,
    Update,
}

/// En lille ikonknap til bjælken. `selected` viser den som trykket ned.
fn icon_button(ui: &mut egui::Ui, icon: &str, hover: &str, enabled: bool, selected: bool) -> egui::Response {
    let text = RichText::new(icon).size(15.0);
    let button = if selected { egui::Button::selectable(true, text) } else { egui::Button::new(text) };
    ui.add_enabled(enabled, button.min_size(Vec2::new(28.0, 24.0))).on_hover_text(hover)
}

/// Tekst drejet 90°, så den læses oppefra og ned, eller nedefra og op med
/// `upward`. Teksten afkortes med … til `max_len`; med `fill` optager den hele
/// `max_len` i højden.
fn rotated_text(
    ui: &mut egui::Ui,
    text: &str,
    font: egui::FontId,
    color: Color32,
    max_len: f32,
    fill: bool,
    upward: bool,
) -> egui::Response {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_owned(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(max_len);
    let galley = ui.painter().layout_job(job);
    let size = galley.size();
    let length = if fill { max_len.max(size.x) } else { size.x };
    let (rect, response) = ui.allocate_exact_size(Vec2::new(size.y, length), egui::Sense::hover());
    // Teksten drejes om sit øverste venstre hjørne. Med uret havner den til
    // venstre for punktet, så det skal være rektanglets øverste højre hjørne;
    // mod uret går den opad og til højre fra nederste venstre hjørne.
    let (corner, angle) = if upward {
        (rect.left_bottom(), -std::f32::consts::FRAC_PI_2)
    } else {
        (rect.right_top(), std::f32::consts::FRAC_PI_2)
    };
    let shape = egui::epaint::TextShape::new(corner, galley, color).with_angle(angle);
    ui.painter().add(shape);
    response
}

/// Den skærm vinduet står på, i skærmpunkter.
fn current_screen(ctx: &egui::Context, frame: &eframe::Frame) -> Option<egui::Rect> {
    let monitor = frame.winit_window()?.current_monitor()?;
    let rect = monitor_rect(&monitor);
    let ppp = ctx.pixels_per_point();
    Some(egui::Rect::from_min_max(rect.min / ppp, rect.max / ppp))
}
