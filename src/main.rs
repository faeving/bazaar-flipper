//! bazauc: a desktop app for finding Hypixel SkyBlock Bazaar and Auction House flips.
//!
//! Bazaar rules used here (Hypixel SkyBlock Wiki, edited Nov 2026):
//! * 1.25% tax on sales, -0.125% per Bazaar Flipper level (max 2 -> 1%).
//!   Mayor Derpy multiplies taxes by 4. Tax is applied when you claim.
//! * Up to 71,680 items per order; 14 order slots, +7 per Bazaar Flipper level.
//! * Orders expire after 7 days. 15B coins of orders per day (resets 00:00 GMT).
//! * NPCs buy at most 500M coins of items from you per day.
//!
//! API naming note:
//! * `sell_summary` = existing BUY ORDERS (what insta-sellers receive), [0] = highest.
//! * `buy_summary`  = existing SELL OFFERS (what insta-buyers pay), [0] = lowest.
//! * quick_status `sell*` fields describe `sell_summary`, `buy*` describe `buy_summary`.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use eframe::egui::{self, Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};

mod auction;
use auction::AhFilters;

const BAZAAR_URL: &str = "https://api.hypixel.net/v2/skyblock/bazaar";
const ITEMS_URL: &str = "https://api.hypixel.net/v2/resources/skyblock/items";
const ELECTION_URL: &str = "https://api.hypixel.net/v2/resources/skyblock/election";
const MAX_ORDER: f64 = 71_680.0;
const ORDER_EXPIRY_SECS: u64 = 7 * 24 * 3600;
const HISTORY_CAP: usize = 720;

const GREEN: Color32 = Color32::from_rgb(90, 200, 120);
const RED: Color32 = Color32::from_rgb(235, 90, 90);
const ORANGE: Color32 = Color32::from_rgb(240, 170, 60);
const GOLD: Color32 = Color32::from_rgb(255, 200, 60);
const BLUE: Color32 = Color32::from_rgb(100, 160, 255);

// ======================= API types =======================

#[derive(Deserialize)]
struct ApiBazaar {
    success: bool,
    #[serde(rename = "lastUpdated", default)]
    last_updated: u64,
    #[serde(default)]
    products: HashMap<String, ApiProduct>,
}

#[derive(Deserialize)]
struct ApiProduct {
    product_id: String,
    #[serde(default)]
    sell_summary: Vec<BookEntry>,
    #[serde(default)]
    buy_summary: Vec<BookEntry>,
    quick_status: ApiQuick,
}

#[derive(Deserialize, Clone)]
struct BookEntry {
    #[serde(default)]
    amount: u64,
    #[serde(rename = "pricePerUnit")]
    price: f64,
    #[serde(default)]
    orders: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ApiQuick {
    #[serde(default)]
    sell_moving_week: u64,
    #[serde(default)]
    buy_moving_week: u64,
    #[serde(default)]
    sell_orders: u64,
    #[serde(default)]
    buy_orders: u64,
}

#[derive(Deserialize)]
struct ApiItems {
    success: bool,
    #[serde(default)]
    items: Vec<ApiItem>,
}

#[derive(Deserialize)]
struct ApiItem {
    id: String,
    name: Option<String>,
    npc_sell_price: Option<f64>,
}

#[derive(Deserialize)]
struct ApiElection {
    success: bool,
    mayor: Option<ApiMayor>,
}

#[derive(Deserialize)]
struct ApiMayor {
    name: String,
    #[serde(default)]
    perks: Vec<ApiPerk>,
    minister: Option<ApiMinister>,
}

#[derive(Deserialize)]
struct ApiMinister {
    name: String,
    perk: Option<ApiPerk>,
}

#[derive(Deserialize, Clone)]
struct ApiPerk {
    name: String,
    #[serde(default)]
    description: String,
}

// ======================= App data =======================

#[derive(Clone)]
struct Product {
    id: String,
    /// Highest buy order (= insta-sell price).
    top_buy: Option<f64>,
    /// Lowest sell offer (= insta-buy price).
    top_sell: Option<f64>,
    buy_book: Vec<BookEntry>,
    sell_book: Vec<BookEntry>,
    /// Items insta-sold last 7 days (fills buy orders).
    week_insta_sells: u64,
    /// Items insta-bought last 7 days (fills sell offers).
    week_insta_buys: u64,
    buy_order_count: u64,
    sell_offer_count: u64,
}

struct Snapshot {
    last_updated: u64,
    products: HashMap<String, Product>,
}

#[derive(Clone)]
struct ItemInfo {
    name: String,
    npc_price: Option<f64>,
}

#[derive(Clone)]
struct MayorInfo {
    mayor: String,
    minister: String,
    perks: Vec<ApiPerk>,
    tax_mult: f64,
}

enum Msg {
    Bazaar(Result<Snapshot, String>),
    Items(Result<HashMap<String, ItemInfo>, String>),
    Mayor(Result<MayorInfo, String>),
    Auctions(Result<auction::AhSnapshot, String>),
    Ended(Result<Vec<auction::Sale>, String>),
}

/// Everything here is saved between app launches.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Saved {
    f: Filters,
    auto_refresh: bool,
    refresh_secs: u32,
    favorites: HashSet<String>,
    orders: Vec<TrackedOrder>,
    alert_on_outbid: bool,
    tab: Tab,
    sort: [(usize, bool); 3],
    plan_hours: f64,
    ah: AhFilters,
    ah_sort: (usize, bool),
    sales: HashMap<String, Vec<(u64, f64)>>,
}

impl Default for Saved {
    fn default() -> Self {
        Self {
            f: Filters::default(),
            auto_refresh: true,
            refresh_secs: 30,
            favorites: HashSet::new(),
            orders: Vec::new(),
            alert_on_outbid: true,
            tab: Tab::Flips,
            sort: [(6, true), (5, true), (6, true)],
            plan_hours: 2.0,
            ah: AhFilters::default(),
            ah_sort: (5, true),
            sales: HashMap::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct Filters {
    search: String,
    favorites_only: bool,
    budget: f64,
    flipper_level: u8,
    use_mayor_tax: bool,
    min_week_volume: f64,
    min_margin: f64,
    max_price: f64,
    min_roi: f64,
    max_roi: f64,
    max_competition: f64,
    hide_risky: bool,
}

impl Default for Filters {
    fn default() -> Self {
        Self {
            search: String::new(),
            favorites_only: false,
            budget: 10_000_000.0,
            flipper_level: 0,
            use_mayor_tax: true,
            min_week_volume: 100_000.0,
            min_margin: 1.0,
            max_price: 0.0,
            min_roi: 0.0,
            max_roi: 100.0,
            max_competition: 0.0,
            hide_risky: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
enum Tab {
    Flips,
    Npc,
    Watchlist,
    Planner,
    Auction,
    Orders,
    Info,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
enum OrderKind {
    Buy,
    Sell,
}

#[derive(Serialize, Deserialize, Clone)]
struct TrackedOrder {
    id: String,
    kind: OrderKind,
    price: f64,
    amount: f64,
    placed_unix: u64,
}

/// A flip calculation for one product.
struct Calc {
    buy: f64,
    sell: f64,
    margin: f64,
    roi: f64,
    hourly: f64,
    coins_h: f64,
    risks: Vec<&'static str>,
}

#[derive(Clone)]
enum Key {
    N(f64),
    S(String),
}

struct Row {
    id: String,
    cells: Vec<(String, Option<Color32>)>,
    keys: Vec<Key>,
    tooltip: Option<String>,
}

// ======================= Networking =======================

fn http() -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .user_agent("bazauc/0.3")
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|e| e.to_string())
}

fn get_json<T: serde::de::DeserializeOwned>(url: &str) -> Result<T, String> {
    http()?
        .get(url)
        .send()
        .and_then(|r| r.error_for_status())
        .map_err(|e| format!("network error: {e}"))?
        .json()
        .map_err(|e| format!("bad response: {e}"))
}

fn fetch_bazaar() -> Result<Snapshot, String> {
    let r: ApiBazaar = get_json(BAZAAR_URL)?;
    if !r.success {
        return Err("Hypixel API returned success=false".into());
    }
    let products = r
        .products
        .into_values()
        .map(|p| {
            let q = p.quick_status;
            (
                p.product_id.clone(),
                Product {
                    id: p.product_id,
                    top_buy: p.sell_summary.first().map(|o| o.price),
                    top_sell: p.buy_summary.first().map(|o| o.price),
                    buy_book: p.sell_summary.into_iter().take(8).collect(),
                    sell_book: p.buy_summary.into_iter().take(8).collect(),
                    week_insta_sells: q.sell_moving_week,
                    week_insta_buys: q.buy_moving_week,
                    buy_order_count: q.sell_orders,
                    sell_offer_count: q.buy_orders,
                },
            )
        })
        .collect();
    Ok(Snapshot { last_updated: r.last_updated, products })
}

fn fetch_items() -> Result<HashMap<String, ItemInfo>, String> {
    let r: ApiItems = get_json(ITEMS_URL)?;
    if !r.success {
        return Err("items API returned success=false".into());
    }
    Ok(r.items
        .into_iter()
        .map(|i| {
            let name = i.name.map(|n| strip_codes(&n)).unwrap_or_else(|| pretty_id(&i.id));
            (i.id, ItemInfo { name, npc_price: i.npc_sell_price.filter(|p| *p > 0.0) })
        })
        .collect())
}

fn fetch_mayor() -> Result<MayorInfo, String> {
    let r: ApiElection = get_json(ELECTION_URL)?;
    let m = r.mayor.filter(|_| r.success).ok_or("no mayor data")?;
    let mut perks = m.perks.clone();
    let minister = match m.minister {
        Some(min) => {
            if let Some(p) = min.perk {
                perks.push(p);
            }
            min.name
        }
        None => "-".into(),
    };
    // Derpy's "QUAD TAXES!!!" multiplies taxes by 4.
    let quad = m.name.eq_ignore_ascii_case("derpy")
        || perks.iter().any(|p| p.name.to_uppercase().contains("QUAD TAX"));
    Ok(MayorInfo { mayor: m.name, minister, perks, tax_mult: if quad { 4.0 } else { 1.0 } })
}

// ======================= Helpers =======================

fn strip_codes(s: &str) -> String {
    let mut out = String::new();
    let mut skip = false;
    for c in s.chars() {
        if skip {
            skip = false;
        } else if c == '§' {
            skip = true;
        } else {
            out.push(c);
        }
    }
    out
}

fn pretty_id(id: &str) -> String {
    let id = id.strip_prefix("ENCHANTMENT_").map(|s| s.to_string()).unwrap_or(id.to_string());
    id.split(['_', ':'])
        .filter(|w| !w.is_empty())
        .map(|w| {
            let mut c = w.chars();
            match c.next() {
                Some(f) => f.to_uppercase().collect::<String>() + &c.as_str().to_lowercase(),
                None => String::new(),
            }
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn coins(v: f64) -> String {
    let a = v.abs();
    if a >= 999_995_000.0 {
        format!("{:.2}B", v / 1e9)
    } else if a >= 1e6 {
        format!("{:.2}M", v / 1e6)
    } else if a >= 1e4 {
        format!("{:.1}k", v / 1e3)
    } else if a >= 100.0 {
        format!("{:.0}", v)
    } else {
        format!("{:.1}", v)
    }
}

fn parse_coins(s: &str) -> Option<f64> {
    let s = s.trim().to_lowercase().replace([',', ' '], "");
    let (num, mult) = match s.chars().last()? {
        'k' => (&s[..s.len() - 1], 1e3),
        'm' => (&s[..s.len() - 1], 1e6),
        'b' => (&s[..s.len() - 1], 1e9),
        _ => (&s[..], 1.0),
    };
    num.parse::<f64>().ok().map(|n| n * mult)
}

fn duration_str(hours: f64) -> String {
    if !hours.is_finite() {
        return "never".into();
    }
    let mins = (hours * 60.0).round() as u64;
    if mins < 1 {
        "< 1 min".into()
    } else if mins < 60 {
        format!("{mins} min")
    } else if mins < 60 * 48 {
        format!("{}h {}m", mins / 60, mins % 60)
    } else {
        format!("{:.1} days", hours / 24.0)
    }
}

fn now_unix() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn margin_color(v: f64) -> Color32 {
    if v > 0.0 {
        GREEN
    } else {
        RED
    }
}

fn cmp_keys(a: &Key, b: &Key) -> std::cmp::Ordering {
    match (a, b) {
        (Key::N(x), Key::N(y)) => x.total_cmp(y),
        (Key::S(x), Key::S(y)) => x.to_lowercase().cmp(&y.to_lowercase()),
        _ => std::cmp::Ordering::Equal,
    }
}

/// A DragValue for coin amounts that accepts typing "10m", "2.5k", "1b".
fn coin_input(ui: &mut egui::Ui, v: &mut f64, speed: f64) -> egui::Response {
    ui.add(
        egui::DragValue::new(v)
            .speed(speed)
            .range(0.0..=1e12)
            .custom_formatter(|n, _| coins(n))
            .custom_parser(parse_coins),
    )
}

// ======================= App =======================

struct App {
    s: Saved,
    tx: Sender<Msg>,
    rx: Receiver<Msg>,
    snapshot: Option<Snapshot>,
    items: HashMap<String, ItemInfo>,
    mayor: Option<MayorInfo>,
    loading: bool,
    last_fetch: Option<Instant>,
    error: Option<String>,
    start: Instant,
    history: HashMap<String, Vec<(f64, f64, f64)>>,
    selected: Option<String>,
    prev_selected: Option<String>,
    calc_amount: f64,
    new_kind: OrderKind,
    new_price: f64,
    new_amount: f64,
    last_alert_count: usize,
    ah: Option<auction::AhSnapshot>,
    ah_loading: bool,
    ah_last: Option<Instant>,
    ah_error: Option<String>,
    ah_selected: Option<String>,
    ended_last: Option<Instant>,
    seen_ended: HashSet<String>,
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let s: Saved = cc
            .storage
            .and_then(|st| eframe::get_value(st, eframe::APP_KEY))
            .unwrap_or_default();
        let (tx, rx) = channel();
        let mut style = (*cc.egui_ctx.style()).clone();
        style.spacing.item_spacing = Vec2::new(8.0, 6.0);
        style.spacing.button_padding = Vec2::new(10.0, 4.0);
        cc.egui_ctx.set_style(style);

        let app = Self {
            s,
            tx,
            rx,
            snapshot: None,
            items: HashMap::new(),
            mayor: None,
            loading: false,
            last_fetch: None,
            error: None,
            start: Instant::now(),
            history: HashMap::new(),
            selected: None,
            prev_selected: None,
            calc_amount: 1024.0,
            new_kind: OrderKind::Buy,
            new_price: 0.0,
            new_amount: 1024.0,
            last_alert_count: 0,
            ah: None,
            ah_loading: false,
            ah_last: None,
            ah_error: None,
            ah_selected: None,
            ended_last: None,
            seen_ended: HashSet::new(),
        };
        app.spawn(&cc.egui_ctx, || Msg::Items(fetch_items()));
        app.spawn(&cc.egui_ctx, || Msg::Mayor(fetch_mayor()));
        app
    }

    fn spawn(&self, ctx: &egui::Context, job: impl FnOnce() -> Msg + Send + 'static) {
        let tx = self.tx.clone();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let _ = tx.send(job());
            ctx.request_repaint();
        });
    }

    fn refresh(&mut self, ctx: &egui::Context) {
        if self.loading {
            return;
        }
        self.loading = true;
        self.last_fetch = Some(Instant::now());
        self.spawn(ctx, || Msg::Bazaar(fetch_bazaar()));
    }

    fn tax(&self) -> f64 {
        let base = 1.25 - 0.125 * self.s.f.flipper_level.min(2) as f64;
        let mult = if self.s.f.use_mayor_tax {
            self.mayor.as_ref().map_or(1.0, |m| m.tax_mult)
        } else {
            1.0
        };
        base * mult
    }

    fn name(&self, id: &str) -> String {
        self.items.get(id).map(|i| i.name.clone()).unwrap_or_else(|| pretty_id(id))
    }

    fn calc(&self, p: &Product) -> Option<Calc> {
        let buy = p.top_buy? + 0.1;
        let sell = p.top_sell? - 0.1;
        let margin = sell * (1.0 - self.tax() / 100.0) - buy;
        let roi = margin / buy * 100.0;
        let hourly = p.week_insta_sells.min(p.week_insta_buys) as f64 / 168.0;
        let mut risks = Vec::new();
        if roi > 100.0 {
            risks.push("Huge spread: market may be manipulated or dead");
        }
        if hourly < 50.0 {
            risks.push("Very low volume: orders may take a long time to fill");
        }
        if p.buy_order_count > 300 {
            risks.push("Heavy competition: you will be outbid often");
        }
        if p.week_insta_sells as f64 > 0.0
            && (p.week_insta_buys as f64 / p.week_insta_sells as f64) < 0.3
        {
            risks.push("Few insta-buyers: your sell offer may sit unsold");
        }
        if buy <= 1.0 {
            risks.push("Price near 0.1: >3 such buy orders can trigger the anti-cheat cooldown");
        }
        Some(Calc { buy, sell, margin, roi, hourly, coins_h: margin * hourly, risks })
    }

    fn matches_search(&self, id: &str) -> bool {
        if self.s.f.favorites_only && !self.s.favorites.contains(id) {
            return false;
        }
        let q = self.s.f.search.trim().to_lowercase();
        q.is_empty() || id.to_lowercase().contains(&q) || self.name(id).to_lowercase().contains(&q)
    }

    fn afford(&self, price: f64) -> Option<f64> {
        (self.s.f.budget > 0.0).then(|| (self.s.f.budget / price).floor().min(MAX_ORDER))
    }

    // ---------- Row builders ----------

    fn flip_rows(&self, watch_only: bool) -> Vec<Row> {
        let Some(snap) = &self.snapshot else { return vec![] };
        let f = &self.s.f;
        let mut rows = Vec::new();
        for p in snap.products.values() {
            if watch_only {
                if !self.s.favorites.contains(&p.id) {
                    continue;
                }
            } else if !self.matches_search(&p.id) {
                continue;
            }
            let Some(c) = self.calc(p) else { continue };
            if !watch_only {
                let ok = c.margin >= f.min_margin
                    && c.roi >= f.min_roi
                    && (f.max_roi <= 0.0 || c.roi <= f.max_roi)
                    && p.week_insta_sells as f64 >= f.min_week_volume
                    && p.week_insta_buys as f64 >= f.min_week_volume
                    && (f.max_price <= 0.0 || c.buy <= f.max_price)
                    && (f.max_competition <= 0.0 || p.buy_order_count as f64 <= f.max_competition)
                    && !(f.hide_risky && !c.risks.is_empty());
                if !ok {
                    continue;
                }
            }
            let name = self.name(&p.id);
            let risk = if c.risks.is_empty() { String::new() } else { format!("⚠ {}", c.risks.len()) };
            let mut cells = vec![
                (name.clone(), None),
                (coins(c.buy), None),
                (coins(c.sell), None),
                (coins(c.margin), Some(margin_color(c.margin))),
                (format!("{:.1}%", c.roi), Some(margin_color(c.roi))),
                (coins(c.hourly), None),
                (coins(c.coins_h), Some(GOLD)),
                (
                    format!("{} / {}", p.buy_order_count, p.sell_offer_count),
                    (p.buy_order_count > 300).then_some(ORANGE),
                ),
            ];
            let mut keys = vec![
                Key::S(name),
                Key::N(c.buy),
                Key::N(c.sell),
                Key::N(c.margin),
                Key::N(c.roi),
                Key::N(c.hourly),
                Key::N(c.coins_h),
                Key::N(p.buy_order_count as f64),
            ];
            if !watch_only {
                let afford = self.afford(c.buy);
                cells.push((afford.map_or("-".into(), qty), None));
                cells.push((afford.map_or("-".into(), |a| coins(a * c.margin)), Some(GREEN)));
                keys.push(Key::N(afford.unwrap_or(0.0)));
                keys.push(Key::N(afford.unwrap_or(0.0) * c.margin));
            }
            cells.push((risk, Some(ORANGE)));
            keys.push(Key::N(c.risks.len() as f64));
            let tooltip = (!c.risks.is_empty()).then(|| c.risks.join("\n"));
            rows.push(Row { id: p.id.clone(), cells, keys, tooltip });
        }
        rows
    }

    fn npc_rows(&self) -> Vec<Row> {
        let Some(snap) = &self.snapshot else { return vec![] };
        let f = &self.s.f;
        let mut rows = Vec::new();
        for p in snap.products.values() {
            let Some(npc) = self.items.get(&p.id).and_then(|i| i.npc_price) else { continue };
            if !self.matches_search(&p.id) {
                continue;
            }
            let (Some(top_buy), Some(top_sell)) = (p.top_buy, p.top_sell) else { continue };
            let order = top_buy + 0.1;
            let profit_order = npc - order;
            let profit_insta = npc - top_sell;
            if profit_order <= 0.0 || (f.max_price > 0.0 && order > f.max_price) {
                continue;
            }
            let hourly = p.week_insta_sells as f64 / 168.0;
            let name = self.name(&p.id);
            // NPCs take at most 500M coins/day: cap the daily profit accordingly.
            let daily_items = (500_000_000.0 / npc).min(hourly * 24.0);
            rows.push(Row {
                id: p.id.clone(),
                cells: vec![
                    (name.clone(), None),
                    (coins(npc), None),
                    (coins(top_sell), None),
                    (coins(profit_insta), Some(margin_color(profit_insta))),
                    (coins(order), None),
                    (coins(profit_order), Some(GREEN)),
                    (coins(hourly), None),
                    (coins(profit_order * hourly), Some(GOLD)),
                    (coins(daily_items * profit_order), Some(GREEN)),
                ],
                keys: vec![
                    Key::S(name),
                    Key::N(npc),
                    Key::N(top_sell),
                    Key::N(profit_insta),
                    Key::N(order),
                    Key::N(profit_order),
                    Key::N(hourly),
                    Key::N(profit_order * hourly),
                    Key::N(daily_items * profit_order),
                ],
                tooltip: None,
            });
        }
        rows
    }

    // ---------- Generic sortable table ----------

    fn draw_table(&mut self, ui: &mut egui::Ui, sort_idx: usize, headers: &[&str], mut rows: Vec<Row>, auction: bool) {
        let (mut col, mut desc) = if auction { self.s.ah_sort } else { self.s.sort[sort_idx] };
        if col >= headers.len() {
            col = 0;
        }
        rows.sort_by(|a, b| {
            let o = cmp_keys(&a.keys[col], &b.keys[col]);
            if desc {
                o.reverse()
            } else {
                o
            }
        });

        ui.label(RichText::new(format!("{} items  -  click a row for details, click a column title to sort", rows.len())).weak());

        let mut clicked: Option<String> = None;
        let mut toggle_fav: Option<String> = None;
        let mut new_sort: Option<usize> = None;
        let favs = &self.s.favorites;
        let selected = if auction { self.ah_selected.clone() } else { self.selected.clone() };
        let height = ui.available_height();

        let mut tb = TableBuilder::new(ui)
            .striped(true)
            .sense(Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .max_scroll_height(height);
        if !auction {
            tb = tb.column(Column::exact(30.0));
        }
        tb.column(Column::initial(if auction { 300.0 } else { 210.0 }).at_least(120.0).resizable(true).clip(true))
            .columns(Column::auto().at_least(60.0).resizable(true), headers.len() - 1)
            .header(26.0, |mut header| {
                if !auction {
                    header.col(|ui| {
                        ui.label(RichText::new("★").color(GOLD));
                    });
                }
                for (i, h) in headers.iter().enumerate() {
                    header.col(|ui| {
                        let arrow = if i == col { if desc { " v" } else { " ^" } } else { "" };
                        let mut text = RichText::new(format!("{h}{arrow}")).strong();
                        if i == col {
                            text = text.color(GOLD);
                        }
                        if ui.add(egui::Button::new(text).frame(false)).clicked() {
                            new_sort = Some(i);
                        }
                    });
                }
            })
            .body(|body| {
                body.rows(26.0, rows.len(), |mut row| {
                    let r = &rows[row.index()];
                    row.set_selected(selected.as_deref() == Some(r.id.as_str()));
                    if !auction { row.col(|ui| {
                        let fav = favs.contains(&r.id);
                        let star = RichText::new(if fav { "★" } else { "☆" }).color(if fav { GOLD } else { Color32::GRAY });
                        if ui.add(egui::Button::new(star).frame(false)).on_hover_text("Add to / remove from Watchlist").clicked() {
                            toggle_fav = Some(r.id.clone());
                        }
                    }); }
                    for (text, color) in &r.cells {
                        row.col(|ui| {
                            let mut t = RichText::new(text);
                            if let Some(c) = color {
                                t = t.color(*c);
                            }
                            let resp = ui.add(egui::Label::new(t).selectable(false));
                            if let (Some(tip), true) = (&r.tooltip, text.starts_with('⚠')) {
                                resp.on_hover_text(tip);
                            }
                        });
                    }
                    if row.response().clicked() {
                        clicked = Some(r.id.clone());
                    }
                });
            });

        if let Some(i) = new_sort {
            if i == col {
                desc = !desc;
            } else {
                col = i;
                desc = i != 0; // names A-Z, numbers high-to-low
            }
        }
        if auction {
            self.s.ah_sort = (col, desc);
        } else {
            self.s.sort[sort_idx] = (col, desc);
        }
        if let Some(id) = toggle_fav {
            if !self.s.favorites.remove(&id) {
                self.s.favorites.insert(id);
            }
        } else if let Some(id) = clicked {
            if auction {
                self.ah_selected = if self.ah_selected.as_ref() == Some(&id) { None } else { Some(id) };
                return;
            }
            self.selected = if self.selected.as_ref() == Some(&id) { None } else { Some(id) };
        }
    }

    // ---------- Panels ----------

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top").show(ctx, |ui| {
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.heading(RichText::new("bazauc").color(GOLD).strong());
                ui.separator();
                if ui.add_enabled(!self.loading, egui::Button::new("⟳ Refresh now")).clicked() {
                    self.refresh(ctx);
                }
                ui.checkbox(&mut self.s.auto_refresh, "Auto-refresh every");
                ui.add_enabled(
                    self.s.auto_refresh,
                    egui::Slider::new(&mut self.s.refresh_secs, 10..=300).suffix(" s"),
                );
                if self.loading {
                    ui.spinner();
                }
                ui.separator();
                let tax = self.tax();
                let tax_text = RichText::new(format!("Tax: {tax:.3}%")).color(if tax > 1.25 { RED } else { GREEN });
                ui.label(tax_text).on_hover_text("1.25% base, -0.125% per Bazaar Flipper level, x4 when Mayor Derpy is in office");
                if let Some(m) = &self.mayor {
                    ui.label(format!("Mayor: {}  |  Minister: {}", m.mayor, m.minister))
                        .on_hover_text(m.perks.iter().map(|p| format!("{}: {}", p.name, strip_codes(&p.description))).collect::<Vec<_>>().join("\n"));
                }
            });
            ui.add_space(2.0);
            ui.horizontal(|ui| {
                let outbid = self.outbid_count();
                let orders_label = if outbid > 0 { format!("My Orders ⚠{outbid}") } else { format!("My Orders ({})", self.s.orders.len()) };
                for (tab, label) in [
                    (Tab::Flips, "Order Flips".to_string()),
                    (Tab::Npc, "NPC Flips".to_string()),
                    (Tab::Watchlist, format!("Watchlist ({})", self.s.favorites.len())),
                    (Tab::Planner, "Slot Planner".to_string()),
                    (Tab::Auction, "Auction Flips".to_string()),
                    (Tab::Orders, orders_label),
                    (Tab::Info, "How it works".to_string()),
                ] {
                    let mut t = RichText::new(label).size(15.0);
                    if tab == Tab::Orders && outbid > 0 {
                        t = t.color(RED);
                    }
                    ui.selectable_value(&mut self.s.tab, tab, t);
                }
            });
            ui.add_space(4.0);
        });
    }

    fn status_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status").show(ctx, |ui| {
            ui.horizontal(|ui| {
                if let Some(e) = &self.error {
                    ui.label(RichText::new(format!("Error: {e}")).color(RED));
                } else if let Some(s) = &self.snapshot {
                    let age = (now_unix() * 1000).saturating_sub(s.last_updated) / 1000;
                    ui.label(format!("{} Bazaar products loaded  -  Hypixel data is {age}s old", s.products.len()));
                } else {
                    ui.label("Loading Bazaar data...");
                }
                if let (Some(t), true) = (self.last_fetch, self.s.auto_refresh) {
                    let left = (self.s.refresh_secs as f64 - t.elapsed().as_secs_f64()).max(0.0);
                    ui.label(RichText::new(format!("  next refresh in {left:.0}s")).weak());
                }
            });
        });
    }

    fn filters_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("filters").resizable(true).default_width(250.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                ui.heading("Filters");
                ui.add(egui::TextEdit::singleline(&mut self.s.f.search).hint_text("Search items..."));
                ui.checkbox(&mut self.s.f.favorites_only, "★ Watchlist items only");
                ui.checkbox(&mut self.s.f.hide_risky, "Hide risky flips (⚠)");
                ui.separator();

                ui.label(RichText::new("Your budget").strong());
                coin_input(ui, &mut self.s.f.budget, 100_000.0);
                ui.horizontal_wrapped(|ui| {
                    for (label, v) in [("1M", 1e6), ("10M", 1e7), ("50M", 5e7), ("100M", 1e8), ("1B", 1e9)] {
                        if ui.small_button(label).clicked() {
                            self.s.f.budget = v;
                        }
                    }
                });
                ui.separator();

                ui.label(RichText::new("Tax").strong());
                ui.horizontal(|ui| {
                    ui.label("Bazaar Flipper level:");
                    for lvl in 0..=2u8 {
                        ui.selectable_value(&mut self.s.f.flipper_level, lvl, lvl.to_string());
                    }
                });
                ui.checkbox(&mut self.s.f.use_mayor_tax, "Apply current mayor's tax effect")
                    .on_hover_text("Mayor Derpy makes Bazaar taxes 4x");
                ui.separator();

                ui.label(RichText::new("Minimum weekly sales (each side)").strong());
                coin_input(ui, &mut self.s.f.min_week_volume, 5_000.0);
                ui.horizontal_wrapped(|ui| {
                    for (label, v) in [("Any", 0.0), ("10k", 1e4), ("100k", 1e5), ("500k", 5e5), ("1M", 1e6)] {
                        if ui.small_button(label).clicked() {
                            self.s.f.min_week_volume = v;
                        }
                    }
                });
                ui.add_space(4.0);
                egui::Grid::new("num_filters").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Min profit / item");
                    coin_input(ui, &mut self.s.f.min_margin, 10.0);
                    ui.end_row();
                    ui.label("Max buy price / item")
                        .on_hover_text("0 = no limit");
                    coin_input(ui, &mut self.s.f.max_price, 1_000.0);
                    ui.end_row();
                    ui.label("Min ROI %");
                    ui.add(egui::DragValue::new(&mut self.s.f.min_roi).speed(0.5).range(0.0..=10_000.0).suffix("%"));
                    ui.end_row();
                    ui.label("Max ROI %").on_hover_text("Hides markets with absurd spreads (usually manipulated). 0 = no limit");
                    ui.add(egui::DragValue::new(&mut self.s.f.max_roi).speed(1.0).range(0.0..=1e7).suffix("%"));
                    ui.end_row();
                    ui.label("Max competing orders").on_hover_text("Number of buy orders already on the item. 0 = no limit");
                    ui.add(egui::DragValue::new(&mut self.s.f.max_competition).speed(1.0).range(0.0..=10_000.0));
                    ui.end_row();
                });
                ui.add_space(6.0);
                if ui.button("Reset filters").clicked() {
                    self.s.f = Filters::default();
                }
                ui.separator();
                ui.label(RichText::new("Alerts").strong());
                ui.checkbox(&mut self.s.alert_on_outbid, "Flash taskbar when I'm outbid");
            });
        });
    }

    fn detail_panel(&mut self, ctx: &egui::Context) {
        let Some(id) = self.selected.clone() else { return };
        let Some(p) = self.snapshot.as_ref().and_then(|s| s.products.get(&id)).cloned() else { return };
        if self.prev_selected.as_ref() != Some(&id) {
            self.prev_selected = Some(id.clone());
            self.new_kind = OrderKind::Buy;
            self.new_price = p.top_buy.map_or(0.0, |v| v + 0.1);
            let fit = self.afford(self.new_price.max(0.1)).unwrap_or(1024.0).clamp(1.0, MAX_ORDER);
            self.calc_amount = fit;
            self.new_amount = fit;
        }
        let name = self.name(&id);
        let tax = self.tax();
        let c = self.calc(&p);
        let npc = self.items.get(&id).and_then(|i| i.npc_price);

        egui::SidePanel::right("detail").resizable(true).default_width(370.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.heading(RichText::new(&name).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("✖").on_hover_text("Close").clicked() {
                            self.selected = None;
                        }
                    });
                });
                ui.label(RichText::new(&id).weak().small());
                ui.horizontal(|ui| {
                    let fav = self.s.favorites.contains(&id);
                    if ui.button(if fav { "★ Watching" } else { "☆ Watch" }).clicked() {
                        if fav {
                            self.s.favorites.remove(&id);
                        } else {
                            self.s.favorites.insert(id.clone());
                        }
                    }
                    if ui.button("Copy name").on_hover_text("Paste it into the Bazaar search").clicked() {
                        ui.ctx().copy_text(name.clone());
                    }
                });
                ui.separator();

                egui::Grid::new("prices").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                    let line = |ui: &mut egui::Ui, k: &str, v: String, col: Option<Color32>| {
                        ui.label(k);
                        let mut t = RichText::new(v).strong();
                        if let Some(c) = col {
                            t = t.color(c);
                        }
                        ui.label(t);
                        ui.end_row();
                    };
                    if let Some(c) = &c {
                        line(ui, "Place buy order at", coins(c.buy), Some(BLUE));
                        line(ui, "Place sell offer at", coins(c.sell), Some(BLUE));
                        line(ui, "Profit per item", coins(c.margin), Some(margin_color(c.margin)));
                        line(ui, "ROI", format!("{:.2}%", c.roi), Some(margin_color(c.roi)));
                        line(ui, "Coins / hour (max)", coins(c.coins_h), Some(GOLD));
                    }
                    line(ui, "Insta-buy price", p.top_sell.map_or("-".into(), coins), None);
                    line(ui, "Insta-sell price", p.top_buy.map_or("-".into(), coins), None);
                    if let Some(n) = npc {
                        line(ui, "NPC sell price", coins(n), None);
                    }
                    line(ui, "Insta-sells / hour", coins(p.week_insta_sells as f64 / 168.0), None);
                    line(ui, "Insta-buys / hour", coins(p.week_insta_buys as f64 / 168.0), None);
                    line(ui, "Buy orders / sell offers", format!("{} / {}", p.buy_order_count, p.sell_offer_count), None);
                });
                if let Some(c) = &c {
                    for r in &c.risks {
                        ui.label(RichText::new(format!("⚠ {r}")).color(ORANGE));
                    }
                }
                ui.separator();

                // ----- Profit calculator -----
                ui.label(RichText::new("Profit calculator").strong());
                ui.horizontal(|ui| {
                    ui.label("Amount:");
                    ui.add(egui::DragValue::new(&mut self.calc_amount).speed(16.0).range(1.0..=MAX_ORDER));
                    if let Some(c) = &c {
                        if ui.small_button("Max for budget").clicked() {
                            self.calc_amount = self.afford(c.buy).unwrap_or(MAX_ORDER).max(1.0);
                        }
                    }
                    if ui.small_button("Max").clicked() {
                        self.calc_amount = MAX_ORDER;
                    }
                });
                if let Some(c) = &c {
                    let n = self.calc_amount;
                    let cost = n * c.buy;
                    let revenue = n * c.sell * (1.0 - tax / 100.0);
                    let fill_buy = n / (p.week_insta_sells as f64 / 168.0);
                    let fill_sell = n / (p.week_insta_buys as f64 / 168.0);
                    egui::Grid::new("calc").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                        ui.label("You pay");
                        ui.label(coins(cost));
                        ui.end_row();
                        ui.label(format!("You get (after {tax:.3}% tax)"));
                        ui.label(coins(revenue));
                        ui.end_row();
                        ui.label("Profit");
                        ui.label(RichText::new(coins(revenue - cost)).strong().color(margin_color(revenue - cost)));
                        ui.end_row();
                        ui.label("Buy order fills in ~");
                        ui.label(duration_str(fill_buy));
                        ui.end_row();
                        ui.label("Sell offer sells in ~");
                        ui.label(duration_str(fill_sell));
                        ui.end_row();
                    });
                    if cost > self.s.f.budget && self.s.f.budget > 0.0 {
                        ui.label(RichText::new("Costs more than your budget").color(RED));
                    }
                    if fill_buy.max(fill_sell) > 7.0 * 24.0 {
                        ui.label(RichText::new("Takes longer than 7 days: the order would expire").color(RED));
                    }
                    ui.label(RichText::new("Fill times assume you get ALL the volume; real fills are slower.").weak().small());
                }
                ui.separator();

                // ----- Chart -----
                ui.label(RichText::new("Price since app opened").strong());
                let hist = self.history.get(&id).cloned().unwrap_or_default();
                draw_chart(ui, &hist);
                ui.separator();

                // ----- Order book -----
                ui.label(RichText::new("Order book").strong());
                ui.columns(2, |cols| {
                    book(&mut cols[0], "buy_book", "Buy orders", &p.buy_book, GREEN);
                    book(&mut cols[1], "sell_book", "Sell offers", &p.sell_book, RED);
                });
                ui.separator();

                // ----- Track order -----
                ui.label(RichText::new("Track an order I placed").strong());
                ui.horizontal(|ui| {
                    if ui.selectable_value(&mut self.new_kind, OrderKind::Buy, "Buy order").clicked() {
                        self.new_price = p.top_buy.map_or(0.0, |v| v + 0.1);
                    }
                    if ui.selectable_value(&mut self.new_kind, OrderKind::Sell, "Sell offer").clicked() {
                        self.new_price = p.top_sell.map_or(0.0, |v| v - 0.1);
                    }
                });
                egui::Grid::new("track").num_columns(2).show(ui, |ui| {
                    ui.label("Price each");
                    ui.add(egui::DragValue::new(&mut self.new_price).speed(0.1).range(0.0..=5e8).max_decimals(1));
                    ui.end_row();
                    ui.label("Amount");
                    ui.add(egui::DragValue::new(&mut self.new_amount).speed(16.0).range(1.0..=MAX_ORDER));
                    ui.end_row();
                });
                if ui.button("+ Add to My Orders").clicked() {
                    self.s.orders.push(TrackedOrder {
                        id: id.clone(),
                        kind: self.new_kind,
                        price: self.new_price,
                        amount: self.new_amount,
                        placed_unix: now_unix(),
                    });
                }
            });
        });
    }

    fn outbid_count(&self) -> usize {
        self.s.orders.iter().filter(|o| self.order_status(o).2).count()
    }

    /// (status text, color, is_outbid, suggested new price)
    fn order_status(&self, o: &TrackedOrder) -> (String, Color32, bool, Option<f64>) {
        let Some(p) = self.snapshot.as_ref().and_then(|s| s.products.get(&o.id)) else {
            return ("waiting for data".into(), Color32::GRAY, false, None);
        };
        match o.kind {
            OrderKind::Buy => match p.top_buy {
                Some(top) if top > o.price + 0.05 => {
                    (format!("OUTBID (top is {})", coins(top)), RED, true, Some(top + 0.1))
                }
                _ => ("✔ Top buy order".into(), GREEN, false, None),
            },
            OrderKind::Sell => match p.top_sell {
                Some(top) if top < o.price - 0.05 => {
                    (format!("UNDERCUT (lowest is {})", coins(top)), RED, true, Some(top - 0.1))
                }
                _ => ("✔ Cheapest sell offer".into(), GREEN, false, None),
            },
        }
    }

    fn orders_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("My Orders");
        ui.label(RichText::new(
            "Add orders from an item's detail panel. The app checks each refresh whether someone outbid or undercut you.",
        ).weak());
        let slots = 14 + 7 * self.s.f.flipper_level.min(2) as usize;
        ui.label(format!("Order slots used: {} / {slots}", self.s.orders.len()));
        ui.separator();
        if self.s.orders.is_empty() {
            ui.label("No tracked orders yet.");
            return;
        }
        let tax = self.tax();
        let mut remove = None;
        let mut update: Option<(usize, f64)> = None;
        let mut select = None;
        let mut flip_to_sell: Option<usize> = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("orders").striped(true).num_columns(9).spacing([14.0, 8.0]).show(ui, |ui| {
                for h in ["Item", "Type", "My price", "Amount", "Status", "Est. profit", "Expires in", "", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (i, o) in self.s.orders.iter().enumerate() {
                    let (status, color, _, suggest) = self.order_status(o);
                    if ui.link(self.name(&o.id)).clicked() {
                        select = Some(o.id.clone());
                    }
                    ui.label(match o.kind { OrderKind::Buy => "Buy order", OrderKind::Sell => "Sell offer" });
                    ui.label(coins(o.price));
                    ui.label(qty(o.amount));
                    ui.label(RichText::new(status).color(color));
                    let p = self.snapshot.as_ref().and_then(|s| s.products.get(&o.id));
                    let profit = match (o.kind, p.and_then(|p| p.top_sell)) {
                        (OrderKind::Buy, Some(ts)) => Some(((ts - 0.1) * (1.0 - tax / 100.0) - o.price) * o.amount),
                        (OrderKind::Sell, _) => Some(o.price * (1.0 - tax / 100.0) * o.amount),
                        _ => None,
                    };
                    let label = match (o.kind, profit) {
                        (OrderKind::Sell, Some(v)) => format!("{} revenue", coins(v)),
                        (_, Some(v)) => coins(v),
                        _ => "-".into(),
                    };
                    ui.label(RichText::new(label).color(profit.map_or(Color32::GRAY, margin_color)));
                    let left = (o.placed_unix + ORDER_EXPIRY_SECS).saturating_sub(now_unix());
                    let exp = RichText::new(duration_str(left as f64 / 3600.0));
                    ui.label(if left < 12 * 3600 { exp.color(ORANGE) } else { exp });
                    ui.horizontal(|ui| {
                        if let Some(np) = suggest {
                            if ui.button(format!("Copy new price {}", coins(np)))
                                .on_hover_text("Copies the price and updates it here. Re-list the order in game at this price.")
                                .clicked()
                            {
                                ui.ctx().copy_text(format!("{np:.1}"));
                                update = Some((i, np));
                            }
                        }
                        if o.kind == OrderKind::Buy
                            && ui.button("Filled - now sell").on_hover_text("Buy order filled: track the sell offer next").clicked()
                        {
                            flip_to_sell = Some(i);
                        }
                    });
                    if ui.button("Remove").on_hover_text("Remove").clicked() {
                        remove = Some(i);
                    }
                    ui.end_row();
                }
            });
        });
        if let Some((i, np)) = update {
            self.s.orders[i].price = np;
            self.s.orders[i].placed_unix = now_unix();
        }
        if let Some(i) = flip_to_sell {
            let id = self.s.orders[i].id.clone();
            let price = self.snapshot.as_ref().and_then(|s| s.products.get(&id)).and_then(|p| p.top_sell).map_or(self.s.orders[i].price, |v| v - 0.1);
            let o = &mut self.s.orders[i];
            o.kind = OrderKind::Sell;
            o.price = price;
            o.placed_unix = now_unix();
        }
        if let Some(i) = remove {
            self.s.orders.remove(i);
        }
        if let Some(id) = select {
            self.selected = Some(id);
        }
    }

    fn planner_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Slot Planner");
        ui.label(RichText::new(
            "Splits your budget across the best flips so you fill your Bazaar order slots. \
             Each flip uses a buy order slot now and a sell offer slot later.",
        ).weak());
        let slots = 14 + 7 * self.s.f.flipper_level.min(2) as usize;
        let free = slots.saturating_sub(self.s.orders.len());
        let flips_n = (free / 2).max(1);
        ui.horizontal(|ui| {
            ui.label(format!("Free slots: {free} of {slots}  -  planning {flips_n} flips."));
            ui.label("Aim to fill each order within");
            ui.add(egui::DragValue::new(&mut self.s.plan_hours).speed(0.25).range(0.25..=168.0).suffix(" h"));
        });
        if self.s.f.budget <= 0.0 {
            ui.label(RichText::new("Set a budget in the Filters panel first.").color(ORANGE));
            return;
        }
        let Some(snap) = &self.snapshot else { return };
        let mut cands: Vec<(&Product, Calc)> = snap
            .products
            .values()
            .filter(|p| self.matches_search(&p.id))
            .filter_map(|p| self.calc(p).map(|c| (p, c)))
            .filter(|(p, c)| {
                c.margin >= self.s.f.min_margin.max(0.1)
                    && c.risks.is_empty()
                    && c.roi <= self.s.f.max_roi.max(1.0)
                    && p.week_insta_sells as f64 >= self.s.f.min_week_volume
                    && p.week_insta_buys as f64 >= self.s.f.min_week_volume
            })
            .collect();
        cands.sort_by(|a, b| b.1.coins_h.total_cmp(&a.1.coins_h));

        let mut left = self.s.f.budget;
        let mut plan = Vec::new();
        for (i, (p, c)) in cands.iter().enumerate() {
            if plan.len() >= flips_n || left < c.buy {
                continue;
            }
            let share = left / (flips_n - plan.len()).max(1) as f64;
            let _ = i;
            // Don't buy more than the market can absorb in the target time (assume ~25% share).
            let by_volume = (c.hourly * self.s.plan_hours * 0.25).floor();
            let qty = (share / c.buy).floor().min(MAX_ORDER).min(by_volume);
            if qty < 1.0 {
                continue;
            }
            left -= qty * c.buy;
            plan.push((p.id.clone(), qty, c.buy, c.sell, qty * c.margin));
        }
        let total_cost: f64 = plan.iter().map(|x| x.1 * x.2).sum();
        let total_profit: f64 = plan.iter().map(|x| x.4).sum();
        ui.horizontal(|ui| {
            ui.label(RichText::new(format!("Invested: {}", coins(total_cost))).strong());
            ui.label(RichText::new(format!("Expected profit: {}", coins(total_profit))).strong().color(GREEN));
            ui.label(RichText::new(format!("Unused: {}", coins(self.s.f.budget - total_cost))).weak());
        });
        ui.separator();
        let mut select = None;
        let mut track = None;
        egui::ScrollArea::vertical().show(ui, |ui| {
            egui::Grid::new("plan").striped(true).num_columns(7).spacing([16.0, 8.0]).show(ui, |ui| {
                for h in ["Item", "Amount", "Buy order @", "Cost", "Sell offer @", "Profit", ""] {
                    ui.label(RichText::new(h).strong());
                }
                ui.end_row();
                for (id, qty, buy, sell, profit) in &plan {
                    if ui.link(self.name(id)).clicked() {
                        select = Some(id.clone());
                    }
                    ui.label(crate::qty(*qty));
                    ui.label(RichText::new(coins(*buy)).color(BLUE));
                    ui.label(coins(qty * buy));
                    ui.label(RichText::new(coins(*sell)).color(BLUE));
                    ui.label(RichText::new(coins(*profit)).color(GREEN));
                    if ui.button("I placed it - track").clicked() {
                        track = Some((id.clone(), *qty, *buy));
                    }
                    ui.end_row();
                }
            });
            if plan.is_empty() {
                ui.label("No safe flips fit your budget and filters. Try lowering the minimum weekly sales.");
            }
        });
        if let Some(id) = select {
            self.selected = Some(id);
        }
        if let Some((id, amount, price)) = track {
            self.s.orders.push(TrackedOrder { id, kind: OrderKind::Buy, price, amount, placed_unix: now_unix() });
        }
    }

    fn info_tab(&self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().show(ui, |ui| {
            ui.heading("How Bazaar flipping works");
            ui.add_space(6.0);
            let p = |ui: &mut egui::Ui, t: &str| {
                ui.label(t);
                ui.add_space(4.0);
            };
            ui.label(RichText::new("Order flipping (the Order Flips tab)").strong().color(GOLD));
            p(ui, "1. Place a BUY ORDER 0.1 coins above the current highest buy order. Players who insta-sell fill it.");
            p(ui, "2. When it fills, claim the items and place a SELL OFFER 0.1 coins below the cheapest sell offer. Players who insta-buy fill it.");
            p(ui, "3. Your profit is the gap between the two prices, minus the Bazaar tax on the sale.");
            ui.add_space(6.0);
            ui.label(RichText::new("NPC flipping (the NPC Flips tab)").strong().color(GOLD));
            p(ui, "Buy items on the Bazaar for less than an NPC pays for them, then sell them to any NPC. NPCs take at most 500M coins of items from you per day.");
            ui.add_space(6.0);
            ui.label(RichText::new("Bazaar rules (Hypixel SkyBlock Wiki, Nov 2026)").strong().color(GOLD));
            for t in [
                "• Tax: 1.25% on sales, taken when you claim. Bazaar Flipper (Community Shop) lowers it by 0.125% per level, to 1% at level 2.",
                "• Mayor Derpy makes taxes 4x. This app reads the current mayor from the Hypixel API and adjusts automatically.",
                "• Up to 71,680 items per order (256 for unstackable items).",
                "• 14 orders at once, +7 per Bazaar Flipper level (28 max).",
                "• Orders expire after 7 days; then you reclaim the coins or items.",
                "• You can place up to 15B coins of orders per day (resets 00:00 GMT).",
                "• At most 1B coins worth of items on sell offer at once.",
                "• Sell offers can't be listed above 10x the 7-day average price.",
                "• More than 3 buy orders at ~0.1 coins on one item can trigger the anti-cheat order cooldown.",
            ] {
                p(ui, t);
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Auction flipping (the Auction Flips tab)").strong().color(GOLD));
            for t in [
                "• Buy a BIN that is listed below the other BINs of the same item, then re-list it just under the next cheapest.",
                "• Items count as the same when their ID, rarity, stars, recombobulator, pet level, skin and attributes match. Enchants, reforges and gems are NOT compared: check the item in game.",
                "• BIN listing fee: 1% under 10M, 2% from 10M to 100M, 2.5% above 100M. Collection tax: 1% when claiming over 1M (4x with Mayor Derpy).",
                "• New BINs can't be bought for 20 seconds, and the API is up to 1 minute old, so bots often take the best deals first.",
                "• You can have 14 auctions listed at once (+3 per co-op member).",
                "• Sales seen / Median sale come from sold auctions the app records while it runs.",
            ] {
                p(ui, t);
            }
            ui.add_space(6.0);
            ui.label(RichText::new("Reading the numbers").strong().color(GOLD));
            for t in [
                "• Sales/hour: the slower side of the flip (insta-sells fill your buy, insta-buys fill your sell).",
                "• Coins/hour: profit per item x sales/hour. It's a maximum. Other flippers share that volume.",
                "• Competition: buy orders / sell offers already on the item. More orders = you get outbid more.",
                "• ⚠ Risk: hover it to see why (manipulation, low volume, heavy competition...).",
                "• Price history only starts when you open the app (Hypixel's API has no history).",
            ] {
                p(ui, t);
            }
        });
    }

    fn handle_messages(&mut self, ctx: &egui::Context) {
        while let Ok(msg) = self.rx.try_recv() {
            match msg {
                Msg::Bazaar(Ok(snap)) => {
                    self.loading = false;
                    self.error = None;
                    let changed = self.snapshot.as_ref().map_or(true, |s| s.last_updated != snap.last_updated);
                    if changed {
                        let t = self.start.elapsed().as_secs_f64();
                        for p in snap.products.values() {
                            if let (Some(b), Some(s)) = (p.top_buy, p.top_sell) {
                                let h = self.history.entry(p.id.clone()).or_default();
                                h.push((t, b, s));
                                if h.len() > HISTORY_CAP {
                                    h.remove(0);
                                }
                            }
                        }
                    }
                    self.snapshot = Some(snap);
                    let outbid = self.outbid_count();
                    if self.s.alert_on_outbid && outbid > self.last_alert_count {
                        ctx.send_viewport_cmd(egui::ViewportCommand::RequestUserAttention(
                            egui::UserAttentionType::Informational,
                        ));
                    }
                    self.last_alert_count = outbid;
                }
                Msg::Bazaar(Err(e)) => {
                    self.loading = false;
                    self.error = Some(e);
                }
                Msg::Items(Ok(items)) => self.items = items,
                Msg::Items(Err(e)) => self.error = Some(format!("item names: {e}")),
                Msg::Mayor(Ok(m)) => self.mayor = Some(m),
                Msg::Mayor(Err(_)) => {}
                Msg::Auctions(r) => {
                    self.ah_loading = false;
                    match r {
                        Ok(a) => {
                            self.ah = Some(a);
                            self.ah_error = None;
                        }
                        Err(e) => self.ah_error = Some(e),
                    }
                }
                Msg::Ended(Ok(sales)) => self.record_sales(sales),
                Msg::Ended(Err(_)) => {}
            }
        }
    }
}

fn book(ui: &mut egui::Ui, id: &str, title: &str, entries: &[BookEntry], color: Color32) {
    ui.label(RichText::new(title).color(color));
    egui::Grid::new(id).num_columns(3).spacing([8.0, 2.0]).show(ui, |ui| {
        ui.label(RichText::new("Price").small().weak());
        ui.label(RichText::new("Amount").small().weak());
        ui.label(RichText::new("#").small().weak());
        ui.end_row();
        for e in entries.iter().take(6) {
            ui.label(RichText::new(coins(e.price)).small());
            ui.label(RichText::new(qty(e.amount as f64)).small());
            ui.label(RichText::new(e.orders.to_string()).small());
            ui.end_row();
        }
    });
}

fn draw_chart(ui: &mut egui::Ui, hist: &[(f64, f64, f64)]) {
    let (resp, painter) = ui.allocate_painter(Vec2::new(ui.available_width(), 150.0), Sense::hover());
    let rect = resp.rect;
    painter.rect_filled(rect, 6.0, ui.visuals().extreme_bg_color);
    let weak = ui.visuals().weak_text_color();
    if hist.len() < 2 {
        painter.text(
            rect.center(),
            Align2::CENTER_CENTER,
            "Collecting prices...\n(one point per refresh)",
            FontId::proportional(12.0),
            weak,
        );
        return;
    }
    let t0 = hist[0].0;
    let t1 = hist.last().unwrap().0.max(t0 + 1.0);
    let mut lo = f64::MAX;
    let mut hi = f64::MIN;
    for &(_, b, s) in hist {
        lo = lo.min(b).min(s);
        hi = hi.max(b).max(s);
    }
    if hi - lo < 1e-9 {
        hi += 1.0;
        lo -= 1.0;
    }
    let (l, r, top, bot) = (rect.left() + 8.0, rect.right() - 8.0, rect.top() + 18.0, rect.bottom() - 18.0);
    let map = |t: f64, v: f64| {
        Pos2::new(
            l + ((t - t0) / (t1 - t0)) as f32 * (r - l),
            bot - ((v - lo) / (hi - lo)) as f32 * (bot - top),
        )
    };
    let buy: Vec<Pos2> = hist.iter().map(|&(t, b, _)| map(t, b)).collect();
    let sell: Vec<Pos2> = hist.iter().map(|&(t, _, s)| map(t, s)).collect();
    painter.add(egui::Shape::line(sell, Stroke::new(2.0_f32, RED)));
    painter.add(egui::Shape::line(buy, Stroke::new(2.0_f32, GREEN)));
    let f = FontId::proportional(11.0);
    painter.text(Pos2::new(l, rect.top() + 3.0), Align2::LEFT_TOP, coins(hi), f.clone(), weak);
    painter.text(Pos2::new(l, rect.bottom() - 3.0), Align2::LEFT_BOTTOM, coins(lo), f.clone(), weak);
    painter.text(Pos2::new(r, rect.top() + 3.0), Align2::RIGHT_TOP, "— sell offer", f.clone(), RED);
    painter.text(Pos2::new(r, rect.bottom() - 3.0), Align2::RIGHT_BOTTOM, "— buy order", f.clone(), GREEN);
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 3.0),
        Align2::CENTER_BOTTOM,
        format!("last {}", duration_str((t1 - t0) / 3600.0)),
        f,
        weak,
    );
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.handle_messages(ctx);
        let due = match self.last_fetch {
            None => true,
            Some(t) => self.s.auto_refresh && t.elapsed().as_secs() >= self.s.refresh_secs as u64,
        };
        if due {
            self.refresh(ctx);
        }
        // Auctions: full download only while the Auction tab is open (it's ~47 pages).
        if self.s.tab == Tab::Auction {
            let ah_due = match self.ah_last {
                None => true,
                Some(t) => self.s.ah.auto_refresh && t.elapsed().as_secs() >= 60,
            };
            if ah_due {
                self.refresh_auctions(ctx);
            }
        }
        // Sold auctions are small: always collect them so sale prices build up.
        if self.ended_last.map_or(true, |t| t.elapsed().as_secs() >= 60) {
            self.refresh_ended(ctx);
        }
        ctx.request_repaint_after(Duration::from_secs(1));

        self.top_bar(ctx);
        self.status_bar(ctx);
        if matches!(self.s.tab, Tab::Flips | Tab::Npc | Tab::Watchlist | Tab::Planner) {
            self.filters_panel(ctx);
        }
        if self.s.tab == Tab::Auction {
            self.auction_filters_panel(ctx);
            self.auction_detail_panel(ctx);
        } else {
            self.detail_panel(ctx);
        }

        egui::CentralPanel::default().show(ctx, |ui| {
            if self.snapshot.is_none() && !matches!(self.s.tab, Tab::Info | Tab::Orders | Tab::Auction) {
                ui.centered_and_justified(|ui| {
                    if self.error.is_some() {
                        ui.label("Couldn't reach the Hypixel API. Check your internet, then press Refresh.");
                    } else {
                        ui.spinner();
                    }
                });
                return;
            }
            match self.s.tab {
                Tab::Flips => {
                    let rows = self.flip_rows(false);
                    self.draw_table(ui, 0, &[
                        "Item", "Buy order @", "Sell offer @", "Profit/item", "ROI", "Sales/hour",
                        "Coins/hour", "Competition", "You can buy", "Budget profit", "Risk",
                    ], rows, false);
                }
                Tab::Npc => {
                    if self.items.is_empty() {
                        ui.label("Loading NPC prices...");
                        return;
                    }
                    let rows = self.npc_rows();
                    self.draw_table(ui, 1, &[
                        "Item", "NPC pays", "Insta-buy @", "Profit (insta)", "Buy order @",
                        "Profit (order)", "Sales/hour", "Coins/hour", "Max / day",
                    ], rows, false);
                }
                Tab::Watchlist => {
                    if self.s.favorites.is_empty() {
                        ui.label("Your watchlist is empty. Click the ☆ next to any item to add it.");
                        return;
                    }
                    let rows = self.flip_rows(true);
                    self.draw_table(ui, 2, &[
                        "Item", "Buy order @", "Sell offer @", "Profit/item", "ROI", "Sales/hour",
                        "Coins/hour", "Competition", "Risk",
                    ], rows, false);
                }
                Tab::Planner => self.planner_tab(ui),
                Tab::Auction => self.auction_tab(ui),
                Tab::Orders => self.orders_tab(ui),
                Tab::Info => self.info_tab(ui),
            }
        });
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        eframe::set_value(storage, eframe::APP_KEY, &self.s);
    }

    fn auto_save_interval(&self) -> Duration {
        Duration::from_secs(15)
    }
}

fn main() -> eframe::Result {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("bazauc - Hypixel SkyBlock flipper")
            .with_inner_size([1450.0, 860.0])
            .with_min_inner_size([900.0, 500.0]),
        ..Default::default()
    };
    // The app id stays "Bazaar Flipper" so saved settings and sale history carry over.
    eframe::run_native("Bazaar Flipper", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Item counts: whole numbers, abbreviated when large.
fn qty(v: f64) -> String {
    if v >= 1e4 {
        coins(v)
    } else {
        format!("{:.0}", v)
    }
}
