//! Skærmbilleder til hjælpen (kun i udviklerversionen, `cargo build` uden
//! `--release`). `KRONOLOG_DEMO=<scene>` fylder en tom testkopi
//! (`KRONOLOG_DATA_DIR`) med opdigtede kunder og registreringer og åbner den
//! visning, scenen viser; `KRONOLOG_DEMO_LANG=da|en` vælger sproget.
//! Billederne tages af `tools/help-screenshots.ps1` og ligger i `assets/help/`.
//! Navnene er opdigtede, fordi repoet er offentligt.

use chrono::Timelike;

use super::*;
use crate::data::{TimeEntry, monday_of};

/// Demodata og scenen fra miljøet, hvis udviklerversionen er startet til det.
/// Kun med en testmappe, så de rigtige data aldrig røres.
/// Giver `true`, når en scene er sat op.
pub(super) fn from_env(app: &mut KronoLogApp, ctx: &egui::Context) -> bool {
    let Ok(scene) = std::env::var("KRONOLOG_DEMO") else { return false };
    if std::env::var_os("KRONOLOG_DATA_DIR").is_none_or(|d| d.is_empty()) {
        return false;
    }
    let english = std::env::var("KRONOLOG_DEMO_LANG").is_ok_and(|l| l == "en");
    app.data.settings.language = if english { crate::i18n::Language::English } else { crate::i18n::Language::Danish };
    crate::i18n::apply(app.data.settings.language);
    app.data.localize_internal_names();
    let demo = fill(&mut app.data, english);
    app.data.help_seen = true;
    // Ellers åbner "Hvad er nyt?", som efter en opdatering.
    app.data.last_version = Some(env!("CARGO_PKG_VERSION").to_owned());
    app.data.theme = ThemeChoice::Light;
    ctx.set_theme(app.data.theme.to_egui());
    app.data.day_panel_open = true;
    app.data.settings.daily_goal = true;
    scene_state(app, &scene, &demo);
    true
}

/// Id'er, scenerne har brug for.
struct Demo {
    nordlys: Id,
    upgrade: Id,
    integration: Id,
    /// Historik viser en hel dag (i dag er måske kun lige begyndt).
    previous_workday: NaiveDate,
}

/// Tekst på det valgte sprog (kun demodata, ikke programmets tekster).
fn t(english: bool, da: &'static str, en: &'static str) -> String {
    if english { en } else { da }.to_owned()
}

fn fill(data: &mut Data, english: bool) -> Demo {
    let hotline = t(english, "Hotline", "Hotline");
    let nordlys = data.add_customer("Nordlys ApS");
    let upgrade = data.add_project(nordlys, &t(english, "Opgradering", "Upgrade"));
    let advice = data.add_project(nordlys, &t(english, "Rådgivning", "Consulting"));
    data.add_project(nordlys, &hotline);
    let bakery = data.add_customer(&t(english, "Bageriet Hvede", "Wheat Bakery"));
    let bakery_hotline = data.add_project(bakery, &hotline);
    let webshop = data.add_project(bakery, "Webshop");
    let fjord = data.add_customer("Fjordtech A/S");
    let integration = data.add_project(fjord, "Integration");
    let fjord_hotline = data.add_project(fjord, &hotline);
    let lager = data.add_customer(&t(english, "Lyngby Lager", "Lakeside Storage"));
    let lager_hotline = data.add_project(lager, &hotline);
    let internal = data.internal_project_id();
    // Den fri pause (frokost) gælder alle demodagene.
    data.settings.free_break_since = Some(Local::now().date_naive() - Duration::days(60));
    data.toggle_favorite(upgrade);
    data.toggle_favorite(fjord_hotline);

    let entry = |project_id, start: DateTime<Local>, minutes: i64, note: Option<&str>, description: String| TimeEntry {
        project_id,
        start,
        end: start + Duration::minutes(minutes),
        note: note.map(str::to_owned),
        description,
    };
    let now = Local::now();
    let now = now - Duration::minutes(now.minute() as i64 % 5) - Duration::seconds(now.second() as i64);
    let today_date = now.date_naive();
    let midnight = |day: NaiveDate| day.and_hms_opt(0, 0, 0).and_then(|d| d.and_local_timezone(Local).single());
    // En arbejdsdag fra kl. 8 (minutter efter midnat, længde, type, note).
    let backup = t(
        english,
        "Backup af databasen og test af gendannelse på den nye server",
        "Database backup and a restore test on the new server",
    );
    let till = t(english, "Kasseapparatet virker ikke", "Till not working");
    let api = t(english, "Test af API", "API testing");
    let day_plan: [(Id, i64, i64, Option<&str>, String); 8] = [
        (upgrade, 8 * 60, 50, None, backup),
        (bakery_hotline, 8 * 60 + 50, 15, Some(NOTE_PHONE), till),
        (upgrade, 9 * 60 + 5, 55, None, String::new()),
        (integration, 10 * 60, 125, None, api),
        (internal, 12 * 60 + 5, 35, Some(NOTE_PAUSE), String::new()),
        (webshop, 12 * 60 + 40, 70, None, String::new()),
        (lager_hotline, 13 * 60 + 50, 20, Some(NOTE_PHONE), String::new()),
        (advice, 14 * 60 + 10, 45, None, String::new()),
    ];
    // Den kørende tid startede for 42 min siden; i dag kun det, der sluttede før.
    let running_from = now - Duration::minutes(42);
    for back in 0..=40 {
        let day = today_date - Duration::days(back);
        let Some(start_of_day) = midnight(day) else { continue };
        if day.weekday().num_days_from_monday() >= 5 {
            continue;
        }
        for (i, (project, start, minutes, note, description)) in day_plan.iter().enumerate() {
            // Lidt variation fra dag til dag (ikke i dag, så noterne passer).
            let minutes = if back == 0 { *minutes } else { minutes + ((back * 7 + i as i64 * 11) % 3) * 5 };
            let e = entry(*project, start_of_day + Duration::minutes(*start), minutes, *note, description.clone());
            if back > 0 || e.end <= running_from {
                data.add_entry(e);
            }
        }
    }
    // Et timebudget, der næsten er brugt (gul procent og advarsel fra 90 %).
    let used = data.project_total(integration).num_minutes();
    data.set_budget(integration, Some(((used * 100 / 93) / 60 * 60) as u32));
    // Afkrydsning kræves fra sidste uge, som ikke er krydset helt af (rød bjælke).
    data.settings.billing_since = Some(monday_of(today_date) - Duration::weeks(1));
    let last_monday = monday_of(today_date) - Duration::weeks(1);
    for day in 0..3 {
        let date = last_monday + Duration::days(day);
        for (project, time) in data.totals_on(date) {
            let rounded = data.rounded(date, project, time).time;
            data.set_billed(date, project, Some(rounded));
        }
    }
    // Krydset af i de forrige dage af ugen; én er ændret bagefter (⚠).
    let monday = today_date - Duration::days(today_date.weekday().num_days_from_monday() as i64);
    let mut date = monday;
    while date < today_date {
        for (project, _) in data.totals_on(date) {
            let rounded = data.rounded(date, project, data.project_day_total(date, project)).time;
            let minutes = if project == webshop && date == monday { rounded - Duration::minutes(15) } else { rounded };
            data.set_billed(date, project, Some(minutes));
        }
        date += Duration::days(1);
    }
    // Den kørende tid.
    data.start_from(upgrade, running_from);
    if let Some(active) = &mut data.active {
        active.description = t(english, "Opdatering af klienter", "Updating clients");
    }
    let mut previous_workday = today_date - Duration::days(1);
    while previous_workday.weekday().num_days_from_monday() >= 5 {
        previous_workday -= Duration::days(1);
    }
    Demo { nordlys, upgrade, integration, previous_workday }
}

fn scene_state(app: &mut KronoLogApp, scene: &str, demo: &Demo) {
    let now = Local::now();
    match scene {
        "move" => {
            let start = app.data.active.as_ref().map_or(now, |a| a.start);
            app.picker = Some(ProjectPicker::moving_from(start + Duration::minutes(25)));
        }
        "call" | "call_search" => {
            if scene == "call_search" {
                app.dialog_search = "nordlys".to_owned();
            }
            let english = app.data.settings.language == crate::i18n::Language::English;
            app.data.unassigned.push(crate::data::UnassignedEntry {
                start: now - Duration::minutes(12),
                end: now - Duration::minutes(3),
                target: CallTarget { project_id: Some(demo.integration), ..Default::default() },
                description: t(english, "Spørgsmål om faktura", "Question about an invoice"),
                caller: "Anne Holm".to_owned(),
            });
            app.call_dialog_open = true;
        }
        // Tre ventende opkald uden flueben, men med et valgt projekt (til egne tjek).
        "calls_none" => {
            for minutes in [90, 60, 30] {
                app.data.unassigned.push(crate::data::UnassignedEntry {
                    start: now - Duration::minutes(minutes),
                    end: now - Duration::minutes(minutes - 5),
                    target: CallTarget::default(),
                    description: String::new(),
                    caller: String::new(),
                });
            }
            app.calls_selected = Some(Vec::new());
            app.call_dialog_target = Some(CallTarget { project_id: Some(demo.integration), ..Default::default() });
            app.call_dialog_open = true;
        }
        "history" => {
            app.tab = Tab::History;
            app.history_view = HistoryView::Summary;
            app.history_date = demo.previous_workday;
            app.history_open.insert(demo.upgrade);
            // Bred nok til alle kolonner.
            app.data.normal_size = Some([400.0, 520.0]);
        }
        // Alle registreringer (ikke et billede i hjælpen; til at se noterne).
        "all" => {
            app.tab = Tab::History;
            app.history_view = HistoryView::All;
            app.history_date = demo.previous_workday;
        }
        "week" => {
            app.tab = Tab::History;
            app.history_view = HistoryView::Week;
            app.data.normal_size = Some([400.0, 520.0]);
        }
        // Sidste uge med røde tider, der mangler flueben (ikke et billede i hjælpen).
        "lastweek" => {
            app.tab = Tab::History;
            app.history_view = HistoryView::Week;
            app.history_date = demo.previous_workday - Duration::weeks(1);
            app.data.normal_size = Some([400.0, 520.0]);
        }
        "lists" => app.open_item_history(Scope::Customer(demo.nordlys)),
        "export" => app.export = Some(ExportDialog::new()),
        "bar" => app.data.compact = true,
        "shortcuts" => app.shortcuts_dialog = Some(ShortcutsDialog::default()),
        // Indstillingerne med Tidsregistrering foldet ud (til egne tjek).
        "settings" => {
            app.settings_open = true;
            app.data.settings_groups = vec!["time".to_owned()];
        }
        "settings_search" => {
            app.settings_open = true;
            app.settings_search = "pause".to_owned();
        }
        "away" => {
            app.away_prompt = Some(AwayPrompt {
                project_id: demo.upgrade,
                from: now - Duration::minutes(31),
                to: now - Duration::minutes(4),
            })
        }
        // Til at se billederne i hjælpen (ikke et billede i sig selv).
        "help" => app.open_help(Some(help::Topic::History)),
        "breathing" => {
            app.data.toggle_pause();
            app.start_breathing();
        }
        _ => {}
    }
    if app.data.compact {
        app.layout = WindowLayout::Bar;
    }
}
