//! Coinforge: a desktop app for finding Hypixel SkyBlock Bazaar flips.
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

mod forge;
mod scene;
mod theme;

use eframe::egui::{self, Align2, Color32, FontId, Pos2, RichText, Sense, Stroke, Vec2};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};
use std::time::{Duration, Instant};
use theme::{btn, check, choose, main_btn, pal, small_btn, Look};

const HYPIXEL: &str = "https://api.hypixel.net/v2/";
const MAX_ORDER: f64 = 71_680.0;
const ORDER_EXPIRY_SECS: u64 = 7 * 24 * 3600;
const HISTORY_CAP: usize = 720;

/// Full address of a Hypixel API call. Debug builds can point at a test server instead.
fn api(path: &str) -> String {
    #[cfg(debug_assertions)]
    if let Ok(base) = std::env::var("COINFORGE_API") {
        return format!("{base}{path}");
    }
    format!("{HYPIXEL}{path}")
}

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
    /// Auction House pages done, out of how many.
    AuctionProgress(usize, usize),
    Auctions(Result<forge::Auctions, String>),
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
    look: Look,
    dark: bool,
    forge: forge::ForgeOpts,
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
            look: Look::Mixed,
            dark: false,
            forge: forge::ForgeOpts::default(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, PartialEq)]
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
    Orders,
    Info,
    Forge,
    /// Removed in v0.4 (kept so older saved settings still load).
    Auction,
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

/// The tools, in menu and tab order.
const TOOLS: [(Tab, &str); 7] = [
    (Tab::Flips, "Order Flips"),
    (Tab::Npc, "NPC Flips"),
    (Tab::Forge, "Golemforge"),
    (Tab::Watchlist, "Watchlist"),
    (Tab::Planner, "Slot Planner"),
    (Tab::Orders, "My Orders"),
    (Tab::Info, "How it works"),
];

fn tool_index(t: Tab) -> usize {
    TOOLS.iter().position(|x| x.0 == t).unwrap_or(0)
}

/// Everything a table depends on. Rows are only rebuilt when one of these changes.
#[derive(PartialEq, Clone)]
struct RowsKey {
    tab: Tab,
    data: u64,
    look: (Look, bool),
    filters: Filters,
    tax: f64,
    favorites: HashSet<String>,
    sort: (usize, bool),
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
        .user_agent(concat!("coinforge/", env!("CARGO_PKG_VERSION")))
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
    let r: ApiBazaar = get_json(&api("skyblock/bazaar"))?;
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
                    buy_book: p.sell_summary,
                    sell_book: p.buy_summary,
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
    let r: ApiItems = get_json(&api("resources/skyblock/items"))?;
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
    let r: ApiElection = get_json(&api("resources/skyblock/election"))?;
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
        pal().good
    } else {
        pal().bad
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
    forge: forge::ForgeState,
    /// Goes up whenever new prices or names arrive.
    data_version: u64,
    rows: Option<(RowsKey, Rc<Vec<Row>>)>,
    /// Best pick per tool for the main menu, with the data version it was worked out from.
    best: Option<(u64, [String; 3])>,
    in_menu: bool,
    menu_pick: usize,
    /// When the menu started sliding away or back.
    slide: Option<Instant>,
    /// When the tab changed, and which side the new one comes from.
    tab_slide: Option<(Instant, f32)>,
    /// What the side panel shows; kept while it slides shut.
    last_detail: Option<Detail>,
    side_art: Option<(bool, egui::TextureHandle)>,
}

#[derive(Clone, PartialEq)]
enum Detail {
    Item(String),
    Craft(&'static str),
}

impl App {
    fn new(cc: &eframe::CreationContext<'_>) -> Self {
        let s: Saved = cc
            .storage
            .and_then(|st| eframe::get_value(st, eframe::APP_KEY))
            .unwrap_or_default();
        let mut s = s;
        if s.tab == Tab::Auction {
            s.tab = Tab::Flips;
        }
        let (tx, rx) = channel();
        theme::apply(&cc.egui_ctx, s.look, s.dark);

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
            forge: forge::ForgeState::default(),
            data_version: 0,
            rows: None,
            best: None,
            in_menu: true,
            menu_pick: 0,
            slide: None,
            tab_slide: None,
            last_detail: None,
            side_art: None,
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
                (coins(c.coins_h), Some(pal().gold)),
                (
                    format!("{} / {}", p.buy_order_count, p.sell_offer_count),
                    (p.buy_order_count > 300).then_some(pal().warn),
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
                cells.push((afford.map_or("-".into(), |a| coins(a * c.margin)), Some(pal().good)));
                keys.push(Key::N(afford.unwrap_or(0.0)));
                keys.push(Key::N(afford.unwrap_or(0.0) * c.margin));
            }
            cells.push((risk, Some(pal().warn)));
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
                    (coins(profit_order), Some(pal().good)),
                    (coins(hourly), None),
                    (coins(profit_order * hourly), Some(pal().gold)),
                    (coins(daily_items * profit_order), Some(pal().good)),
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

    /// Sorted rows for a table, rebuilt only when something they depend on changed.
    fn table_rows(&mut self, sort_idx: usize) -> Rc<Vec<Row>> {
        let key = RowsKey {
            tab: self.s.tab,
            data: self.data_version,
            look: (self.s.look, self.s.dark),
            filters: self.s.f.clone(),
            tax: self.tax(),
            favorites: self.s.favorites.clone(),
            sort: self.s.sort[sort_idx],
        };
        if let Some((k, rows)) = &self.rows {
            if *k == key {
                return rows.clone();
            }
        }
        let mut rows = match self.s.tab {
            Tab::Npc => self.npc_rows(),
            Tab::Watchlist => self.flip_rows(true),
            _ => self.flip_rows(false),
        };
        let (col, desc) = key.sort;
        rows.sort_by(|a, b| {
            let col = if col < a.keys.len() { col } else { 0 };
            let o = cmp_keys(&a.keys[col], &b.keys[col]);
            if desc { o.reverse() } else { o }
        });
        let rows = Rc::new(rows);
        self.rows = Some((key, rows.clone()));
        rows
    }

    fn draw_table(&mut self, ui: &mut egui::Ui, sort_idx: usize, headers: &[&str]) {
        let rows = self.table_rows(sort_idx);
        let (mut col, mut desc) = self.s.sort[sort_idx];
        if col >= headers.len() {
            col = 0;
        }
        ui.label(RichText::new(format!("{} items  -  click a row for details, click a column title to sort", rows.len())).color(pal().muted));

        let mut clicked: Option<String> = None;
        let mut toggle_fav: Option<String> = None;
        let mut new_sort: Option<usize> = None;
        let favs = &self.s.favorites;
        let selected = self.selected.clone();
        let height = ui.available_height();

        egui::ScrollArea::horizontal().auto_shrink(false).show(ui, |ui| {
        TableBuilder::new(ui)
            .striped(true)
            .id_salt(("rows", sort_idx))
            .sense(Sense::click())
            .cell_layout(egui::Layout::left_to_right(egui::Align::Center))
            .max_scroll_height(height)
            .column(Column::exact(30.0))
            .column(Column::initial(210.0).at_least(120.0).resizable(true).clip(true))
            .columns(Column::auto().at_least(54.0).resizable(true), headers.len() - 1)
            .header(26.0, |mut header| {
                header.col(|ui| {
                    ui.label(RichText::new("★").color(pal().gold));
                });
                for (i, h) in headers.iter().enumerate() {
                    header.col(|ui| {
                        let arrow = if i == col { if desc { " v" } else { " ^" } } else { "" };
                        let mut text = RichText::new(format!("{h}{arrow}")).strong();
                        if i == col {
                            text = text.color(pal().gold);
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
                    let chosen = selected.as_deref() == Some(r.id.as_str());
                    row.set_selected(chosen);
                    row.col(|ui| {
                        let fav = favs.contains(&r.id);
                        let color = if chosen { Color32::WHITE } else if fav { pal().gold } else { pal().muted };
                        let star = RichText::new(if fav { "★" } else { "☆" }).color(color);
                        if ui.add(egui::Button::new(star).frame(false)).on_hover_text("Add to / remove from Watchlist").clicked() {
                            toggle_fav = Some(r.id.clone());
                        }
                    });
                    for (text, color) in &r.cells {
                        row.col(|ui| {
                            let mut t = RichText::new(text);
                            // Selected rows are filled with the accent colour, so keep their text white
                            if let (Some(c), false) = (color, chosen) {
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
        });

        if let Some(i) = new_sort {
            if i == col {
                desc = !desc;
            } else {
                col = i;
                desc = i != 0; // names A-Z, numbers high-to-low
            }
        }
        self.s.sort[sort_idx] = (col, desc);
        if let Some(id) = toggle_fav {
            if !self.s.favorites.remove(&id) {
                self.s.favorites.insert(id);
            }
        } else if let Some(id) = clicked {
            self.selected = if self.selected.as_ref() == Some(&id) { None } else { Some(id) };
            self.forge.selected = None;
        }
    }

    // ---------- Panels ----------

    /// Main menu button, tabs and the light/dark switch.
    fn header(&mut self, ui: &mut egui::Ui) {
        let outbid = self.outbid_count();
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            if btn(ui, "Main menu").on_hover_text("Or press Esc").clicked() {
                self.open_menu();
            }
            ui.add_space(6.0);
            for (tab, label) in TOOLS {
                let (label, color) = match tab {
                    Tab::Orders if outbid > 0 => (format!("My Orders ⚠{outbid}"), Some(pal().bad)),
                    Tab::Orders if !self.s.orders.is_empty() => (format!("My Orders ({})", self.s.orders.len()), None),
                    Tab::Watchlist if !self.s.favorites.is_empty() => (format!("Watchlist ({})", self.s.favorites.len()), None),
                    _ => (label.to_string(), None),
                };
                if theme::tab(ui, label, self.s.tab == tab, color).clicked() {
                    self.open_tool(ui.ctx(), tab);
                }
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn(ui, if self.s.dark { "Light mode" } else { "Dark mode" }).clicked() {
                    self.s.dark = !self.s.dark;
                    theme::apply(ui.ctx(), self.s.look, self.s.dark);
                }
            });
        });
    }

    /// How fresh the prices are, or what went wrong.
    fn status_text(&self) -> RichText {
        if let Some(e) = &self.error {
            RichText::new(format!("Error: {e}")).color(pal().bad)
        } else if let Some(s) = &self.snapshot {
            let age = (now_unix() * 1000).saturating_sub(s.last_updated) / 1000;
            RichText::new(format!("Prices are {} old", if age < 120 { format!("{age}s") } else { duration_str(age as f64 / 3600.0) })).color(pal().muted)
        } else {
            RichText::new("Loading prices...").color(pal().muted)
        }
    }

    fn footer(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            if ui.add_enabled_ui(!self.loading, |ui| btn(ui, "Refresh")).inner.clicked() {
                self.refresh(ui.ctx());
            }
            check(ui, &mut self.s.auto_refresh, "Auto-refresh every");
            ui.add_enabled(self.s.auto_refresh, egui::DragValue::new(&mut self.s.refresh_secs).range(10..=300).suffix(" s"));
            ui.separator();
            ui.add(egui::Label::new(self.status_text()).truncate());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                let tax = self.tax();
                ui.label(RichText::new(format!("Tax: {tax:.3}%")).color(if tax > 1.25 { pal().bad } else { pal().good }))
                    .on_hover_text("1.25% base, -0.125% per Bazaar Flipper level, x4 when Mayor Derpy is in office");
                if let Some(m) = &self.mayor {
                    ui.separator();
                    ui.label(format!("Mayor: {}, Minister: {}", m.mayor, m.minister))
                        .on_hover_text(m.perks.iter().map(|p| format!("{}: {}", p.name, strip_codes(&p.description))).collect::<Vec<_>>().join("\n"));
                }
            });
        });
    }

    // ---------- Moving between pages ----------

    fn open_menu(&mut self) {
        if !self.in_menu {
            self.in_menu = true;
            self.menu_pick = tool_index(self.s.tab);
            self.slide = Some(Instant::now());
        }
    }

    fn open_tool(&mut self, ctx: &egui::Context, tab: Tab) {
        let (old, new) = (tool_index(self.s.tab), tool_index(tab));
        if self.in_menu {
            self.in_menu = false;
            self.slide = Some(Instant::now());
        } else if old != new {
            self.tab_slide = Some((Instant::now(), if new > old { 1.0 } else { -1.0 }));
        }
        self.s.tab = tab;
        if tab == Tab::Forge {
            self.selected = None;
            self.scan_if_stale(ctx);
        } else {
            self.forge.selected = None;
        }
    }

    /// Best pick of the first three tools, for the menu.
    fn best_picks(&mut self) -> [String; 3] {
        if let Some((v, b)) = &self.best {
            if *v == self.data_version {
                return b.clone();
            }
        }
        let top = |rows: Vec<Row>, col: usize| {
            rows.into_iter()
                .max_by(|a, b| cmp_keys(&a.keys[col], &b.keys[col]))
                .map_or("Nothing right now".to_string(), |r| r.cells[0].0.clone())
        };
        let forge = self.crafts().into_iter().find(|c| !c.risky() && c.profit.is_some_and(|v| v > 0.0));
        let b = if self.snapshot.is_none() {
            ["Loading".to_string(), "Loading".to_string(), "Loading".to_string()]
        } else {
            [
                top(self.flip_rows(false), 6),
                top(self.npc_rows(), 7),
                forge.map_or("Open to scan prices".into(), |c| format!("{} +{}", c.recipe.name, coins(c.profit.unwrap_or(0.0)))),
            ]
        };
        self.best = Some((self.data_version, b.clone()));
        b
    }

    fn menu_page(&mut self, ui: &mut egui::Ui, screen: egui::Rect) {
        let p = pal();
        let size = if p.glass() { Vec2::new(620.0, 556.0) } else { Vec2::new(900.0, 560.0) };
        let win = egui::Rect::from_center_size(screen.center(), size.min(screen.size() - Vec2::splat(30.0)));
        theme::window(ui.painter(), win);
        let mut body = win.shrink(if p.glass() { 18.0 } else { 5.0 });
        if !p.glass() {
            // Old title strip, with the market picture down the side
            let bar = egui::Rect::from_min_size(body.min, Vec2::new(body.width(), 30.0));
            ui.painter().rect_filled(bar, 0.0, p.acc);
            ui.painter().text(bar.left_center() + Vec2::new(10.0, 0.0), Align2::LEFT_CENTER, "Coinforge", FontId::proportional(19.0), Color32::WHITE);
            body.min.y += 40.0;
            body = body.shrink2(Vec2::new(10.0, 0.0));
            body.max.y -= 8.0;
            let art = egui::Rect::from_min_size(body.min, Vec2::new(210.0, body.height()));
            if self.side_art.as_ref().is_none_or(|a| a.0 != p.dark) {
                self.side_art = Some((p.dark, ui.ctx().load_texture("side", scene::market_side(p.dark), egui::TextureOptions::NEAREST)));
            }
            let part = (art.height() / art.width() * 64.0 / 152.0).min(1.0);
            let uv = egui::Rect::from_min_max(Pos2::new(0.0, 1.0 - part), Pos2::new(1.0, 1.0));
            ui.painter().image(self.side_art.as_ref().unwrap().1.id(), art, uv, Color32::WHITE);
            theme::bevel(ui.painter(), art, false);
            body.min.x = art.right() + 14.0;
        }
        let best = self.best_picks();
        let outbid = self.outbid_count();
        let mut open = None;
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("menu").max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut ui;
        if p.glass() {
            ui.vertical_centered(|ui| ui.label(RichText::new("Coinforge").size(26.0)));
            ui.add_space(4.0);
        }
        theme::pane().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                ui.set_min_height(34.0);
                ui.label("Look");
                let mut changed = choose(ui, &mut self.s.look, &[(Look::Retro, "Retro"), (Look::Apple, "Apple"), (Look::Mixed, "Mixed")]);
                ui.separator();
                ui.label("Colour");
                changed |= choose(ui, &mut self.s.dark, &[(false, "Light"), (true, "Dark")]);
                if changed {
                    theme::apply(ui.ctx(), self.s.look, self.s.dark);
                }
            });
        });
        ui.add_space(4.0);
        theme::pane().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(ui.available_height() - 74.0);
            ui.spacing_mut().item_spacing.y = 2.0;
            let font = egui::TextStyle::Body.resolve(ui.style()).size;
            for (i, (tab, name)) in TOOLS.iter().enumerate() {
                let (rect, resp) = ui.allocate_exact_size(Vec2::new(ui.available_width(), 42.0), Sense::click());
                if resp.hovered() && ui.input(|i| i.pointer.delta() != Vec2::ZERO) {
                    self.menu_pick = i;
                }
                resp.widget_info(|| egui::WidgetInfo::labeled(egui::WidgetType::Button, true, *name));
                let on = self.menu_pick == i;
                let t = ui.ctx().animate_bool_with_time(resp.id, on, 0.12);
                if t > 0.0 {
                    ui.painter().rect_filled(rect, if p.glass() { 21.0 } else { 0.0 }, p.acc.gamma_multiply(t));
                }
                let ink = if on { Color32::WHITE } else { p.text };
                let mid = rect.left_center() + Vec2::new(16.0, 0.0);
                ui.painter().text(mid, Align2::LEFT_CENTER, name, FontId::proportional(font + 3.0), ink);
                let (note, alert) = match tab {
                    Tab::Watchlist => (format!("{} items", self.s.favorites.len()), false),
                    Tab::Orders if outbid > 0 => (format!("{outbid} outbid"), true),
                    Tab::Orders => (format!("{} tracked", self.s.orders.len()), false),
                    Tab::Planner | Tab::Info => (String::new(), false),
                    _ => (best[i].clone(), false),
                };
                let ink = if on { Color32::WHITE } else if alert { p.bad } else { p.muted };
                let clip = ui.painter().with_clip_rect(rect.shrink2(Vec2::new(12.0, 0.0)));
                clip.text(mid + Vec2::new(rect.width() * 0.38, 0.0), Align2::LEFT_CENTER, note, FontId::proportional(font), ink);
                if resp.clicked() {
                    open = Some(*tab);
                }
            }
        });
        ui.add_space(4.0);
        theme::pane().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal(|ui| {
                if ui.add_enabled_ui(!self.loading, |ui| btn(ui, "Refresh")).inner.clicked() {
                    self.refresh(ui.ctx());
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if main_btn(ui, "Open").clicked() {
                        open = Some(TOOLS[self.menu_pick].0);
                    }
                    ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
                        ui.add(egui::Label::new(self.status_text()).truncate());
                    });
                });
            });
        });
        if self.in_menu && self.slide.is_none() && ui.memory(|m| m.focused().is_none()) {
            ui.input(|i| {
                let n = TOOLS.len();
                if i.key_pressed(egui::Key::ArrowDown) {
                    self.menu_pick = (self.menu_pick + 1) % n;
                }
                if i.key_pressed(egui::Key::ArrowUp) {
                    self.menu_pick = (self.menu_pick + n - 1) % n;
                }
                if i.key_pressed(egui::Key::Enter) {
                    open = Some(TOOLS[self.menu_pick].0);
                }
            });
        }
        if let Some(tab) = open {
            self.open_tool(ui.ctx(), tab);
        }
    }

    fn tool_page(&mut self, ui: &mut egui::Ui, screen: egui::Rect) {
        let p = pal();
        let win = screen.shrink(if p.glass() { 14.0 } else { 16.0 });
        theme::window(ui.painter(), win);
        let mut body = win.shrink(if p.glass() { 14.0 } else { 5.0 });
        if !p.glass() {
            let bar = egui::Rect::from_min_size(body.min, Vec2::new(body.width(), 28.0));
            ui.painter().rect_filled(bar, 0.0, p.acc);
            let title = format!("Coinforge: {}", TOOLS[tool_index(self.s.tab)].1);
            ui.painter().text(bar.left_center() + Vec2::new(10.0, 0.0), Align2::LEFT_CENTER, title, FontId::proportional(18.0), Color32::WHITE);
            body.min.y += 36.0;
            body = body.shrink2(Vec2::new(6.0, 0.0));
            body.max.y -= 6.0;
        }
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt("tool").max_rect(body).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut ui;
        let gap = |side: &str| {
            let mut m = egui::Margin::ZERO;
            if side == "top" { m.bottom = 8 } else { m.top = 8 }
            m
        };
        egui::TopBottomPanel::top("tabs").frame(egui::Frame::new().outer_margin(gap("top"))).show_separator_line(false).show_inside(ui, |ui| self.header(ui));
        egui::TopBottomPanel::bottom("foot").frame(theme::pane().outer_margin(gap("bottom"))).show_separator_line(false).show_inside(ui, |ui| self.footer(ui));
        if matches!(self.s.tab, Tab::Flips | Tab::Npc | Tab::Watchlist | Tab::Planner) {
            self.filters_panel(ui);
        }
        self.detail_side(ui);

        // The new tab's contents glide in from the side it sits on.
        let mut shift = 0.0;
        if let Some((t0, dir)) = self.tab_slide {
            let t = t0.elapsed().as_secs_f32() / 0.38;
            if t < 1.0 {
                shift = dir * 150.0 * (1.0 - ease(t));
                ui.set_opacity(ease(t).clamp(0.05, 1.0));
                ui.ctx().request_repaint();
            } else {
                self.tab_slide = None;
            }
        }
        let area = ui.available_rect_before_wrap();
        ui.set_clip_rect(ui.clip_rect().intersect(area.expand(3.0)));
        let mut ui = ui.new_child(egui::UiBuilder::new().id_salt(("tab", tool_index(self.s.tab))).max_rect(area.translate(Vec2::new(shift, 0.0))));
        if self.s.tab == Tab::Forge {
            self.tab_body(&mut ui);
        } else {
            theme::pane().show(&mut ui, |ui| {
                ui.set_min_size(ui.available_size());
                self.tab_body(ui);
            });
        }
    }

    /// Item details or a craft's shopping list, sliding out from the right.
    fn detail_side(&mut self, ui: &mut egui::Ui) {
        let now = if self.s.tab == Tab::Forge {
            self.forge.selected.map(Detail::Craft)
        } else {
            self.selected.clone().map(Detail::Item)
        };
        if now.is_some() {
            self.last_detail = now.clone();
        }
        let frame = theme::pane().outer_margin(egui::Margin { left: 8, ..Default::default() });
        egui::SidePanel::right("detail").frame(frame).show_separator_line(false).resizable(true).default_width(380.0).min_width(330.0).show_animated_inside(ui, now.is_some(), |ui| {
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| match self.last_detail.clone() {
                Some(Detail::Item(id)) => self.item_detail(ui, id),
                Some(Detail::Craft(id)) => self.craft_detail(ui, id),
                None => {}
            });
        });
    }

    fn filters_panel(&mut self, ui: &mut egui::Ui) {
        let frame = theme::pane().outer_margin(egui::Margin { right: 8, ..Default::default() });
        egui::SidePanel::left("filters").frame(frame).show_separator_line(false).resizable(true).default_width(256.0).show_inside(ui, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.heading("Filters");
                ui.add(egui::TextEdit::singleline(&mut self.s.f.search).hint_text("Search items...").margin(egui::Margin::symmetric(10, 5)));
                check(ui, &mut self.s.f.favorites_only, "★ Watchlist items only");
                check(ui, &mut self.s.f.hide_risky, "Hide risky flips (⚠)");
                ui.separator();

                ui.label(RichText::new("Your budget").strong());
                coin_input(ui, &mut self.s.f.budget, 100_000.0);
                ui.horizontal_wrapped(|ui| {
                    for (label, v) in [("1M", 1e6), ("10M", 1e7), ("50M", 5e7), ("100M", 1e8), ("1B", 1e9)] {
                        if small_btn(ui, label).clicked() {
                            self.s.f.budget = v;
                        }
                    }
                });
                ui.separator();

                ui.label(RichText::new("Tax").strong());
                ui.horizontal(|ui| {
                    ui.label("Bazaar Flipper level:");
                    choose(ui, &mut self.s.f.flipper_level, &[(0, "0"), (1, "1"), (2, "2")]);
                });
                check(ui, &mut self.s.f.use_mayor_tax, "Apply current mayor's tax effect")
                    .on_hover_text("Mayor Derpy makes Bazaar taxes 4x");
                ui.separator();

                ui.label(RichText::new("Minimum weekly sales (each side)").strong());
                coin_input(ui, &mut self.s.f.min_week_volume, 5_000.0);
                ui.horizontal_wrapped(|ui| {
                    for (label, v) in [("Any", 0.0), ("10k", 1e4), ("100k", 1e5), ("500k", 5e5), ("1M", 1e6)] {
                        if small_btn(ui, label).clicked() {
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
                if btn(ui, "Reset filters").clicked() {
                    self.s.f = Filters::default();
                }
                ui.separator();
                ui.label(RichText::new("Alerts").strong());
                check(ui, &mut self.s.alert_on_outbid, "Flash taskbar when I'm outbid");
            });
        });
    }

    fn item_detail(&mut self, ui: &mut egui::Ui, id: String) {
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

        ui.spacing_mut().interact_size.y = 20.0;
        ui.horizontal(|ui| {
            ui.heading(RichText::new(&name).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn(ui, "✖").on_hover_text("Close").clicked() {
                    self.selected = None;
                }
            });
        });
        ui.label(RichText::new(&id).color(pal().muted).small());
        ui.horizontal(|ui| {
            let fav = self.s.favorites.contains(&id);
            if btn(ui, if fav { "★ Watching" } else { "☆ Watch" }).clicked() {
                if fav {
                    self.s.favorites.remove(&id);
                } else {
                    self.s.favorites.insert(id.clone());
                }
            }
            if btn(ui, "Copy name").on_hover_text("Paste it into the Bazaar search").clicked() {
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
                line(ui, "Place buy order at", coins(c.buy), Some(pal().info));
                line(ui, "Place sell offer at", coins(c.sell), Some(pal().info));
                line(ui, "Profit per item", coins(c.margin), Some(margin_color(c.margin)));
                line(ui, "ROI", format!("{:.2}%", c.roi), Some(margin_color(c.roi)));
                line(ui, "Coins / hour (max)", coins(c.coins_h), Some(pal().gold));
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
                ui.label(RichText::new(format!("⚠ {r}")).color(pal().warn));
            }
        }
        ui.separator();

        // ----- Profit calculator -----
        ui.label(RichText::new("Profit calculator").strong());
        ui.horizontal(|ui| {
            ui.label("Amount:");
            ui.add(egui::DragValue::new(&mut self.calc_amount).speed(16.0).range(1.0..=MAX_ORDER));
            if let Some(c) = &c {
                if small_btn(ui, "Max for budget").clicked() {
                    self.calc_amount = self.afford(c.buy).unwrap_or(MAX_ORDER).max(1.0);
                }
            }
            if small_btn(ui, "Max").clicked() {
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
                ui.label(RichText::new("Costs more than your budget").color(pal().bad));
            }
            if fill_buy.max(fill_sell) > 7.0 * 24.0 {
                ui.label(RichText::new("Takes longer than 7 days: the order would expire").color(pal().bad));
            }
            ui.label(RichText::new("Fill times assume you get ALL the volume; real fills are slower.").color(pal().muted).small());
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
            book(&mut cols[0], "buy_book", "Buy orders", &p.buy_book, pal().good);
            book(&mut cols[1], "sell_book", "Sell offers", &p.sell_book, pal().bad);
        });
        ui.separator();

        // ----- Track order -----
        ui.label(RichText::new("Track an order I placed").strong());
        ui.horizontal(|ui| {
            if choose(ui, &mut self.new_kind, &[(OrderKind::Buy, "Buy order"), (OrderKind::Sell, "Sell offer")]) {
                self.new_price = match self.new_kind {
                    OrderKind::Buy => p.top_buy.map_or(0.0, |v| v + 0.1),
                    OrderKind::Sell => p.top_sell.map_or(0.0, |v| v - 0.1),
                };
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
        if btn(ui, "+ Add to My Orders").clicked() {
            self.s.orders.push(TrackedOrder {
                id: id.clone(),
                kind: self.new_kind,
                price: self.new_price,
                amount: self.new_amount,
                placed_unix: now_unix(),
            });
        }
    }

    fn outbid_count(&self) -> usize {
        self.s.orders.iter().filter(|o| self.order_status(o).2).count()
    }

    /// (status text, color, is_outbid, suggested new price)
    fn order_status(&self, o: &TrackedOrder) -> (String, Color32, bool, Option<f64>) {
        let Some(p) = self.snapshot.as_ref().and_then(|s| s.products.get(&o.id)) else {
            return ("waiting for data".into(), pal().muted, false, None);
        };
        match o.kind {
            OrderKind::Buy => match p.top_buy {
                Some(top) if top > o.price + 0.05 => {
                    (format!("OUTBID (top is {})", coins(top)), pal().bad, true, Some(top + 0.1))
                }
                _ => ("✔ Top buy order".into(), pal().good, false, None),
            },
            OrderKind::Sell => match p.top_sell {
                Some(top) if top < o.price - 0.05 => {
                    (format!("UNDERCUT (lowest is {})", coins(top)), pal().bad, true, Some(top - 0.1))
                }
                _ => ("✔ Cheapest sell offer".into(), pal().good, false, None),
            },
        }
    }

    fn orders_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("My Orders");
        ui.label(RichText::new(
            "Add orders from an item's detail panel. The app checks each refresh whether someone outbid or undercut you.",
        ).color(pal().muted));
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
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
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
                    ui.label(RichText::new(label).color(profit.map_or(pal().muted, margin_color)));
                    let left = (o.placed_unix + ORDER_EXPIRY_SECS).saturating_sub(now_unix());
                    let exp = RichText::new(duration_str(left as f64 / 3600.0));
                    ui.label(if left < 12 * 3600 { exp.color(pal().warn) } else { exp });
                    ui.horizontal(|ui| {
                        if let Some(np) = suggest {
                            if btn(ui, format!("Copy new price {}", coins(np)))
                                .on_hover_text("Copies the price and updates it here. Re-list the order in game at this price.")
                                .clicked()
                            {
                                ui.ctx().copy_text(format!("{np:.1}"));
                                update = Some((i, np));
                            }
                        }
                        if o.kind == OrderKind::Buy
                            && btn(ui, "Filled - now sell").on_hover_text("Buy order filled: track the sell offer next").clicked()
                        {
                            flip_to_sell = Some(i);
                        }
                    });
                    if btn(ui, "Remove").on_hover_text("Remove").clicked() {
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
            self.forge.selected = None;
        }
    }

    fn planner_tab(&mut self, ui: &mut egui::Ui) {
        ui.heading("Slot Planner");
        ui.label(RichText::new(
            "Splits your budget across the best flips so you fill your Bazaar order slots. \
             Each flip uses a buy order slot now and a sell offer slot later.",
        ).color(pal().muted));
        let slots = 14 + 7 * self.s.f.flipper_level.min(2) as usize;
        let free = slots.saturating_sub(self.s.orders.len());
        let flips_n = (free / 2).max(1);
        ui.horizontal(|ui| {
            ui.label(format!("Free slots: {free} of {slots}  -  planning {flips_n} flips."));
            ui.label("Aim to fill each order within");
            ui.add(egui::DragValue::new(&mut self.s.plan_hours).speed(0.25).range(0.25..=168.0).suffix(" h"));
        });
        if self.s.f.budget <= 0.0 {
            ui.label(RichText::new("Set a budget in the Filters panel first.").color(pal().warn));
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
            ui.label(RichText::new(format!("Expected profit: {}", coins(total_profit))).strong().color(pal().good));
            ui.label(RichText::new(format!("Unused: {}", coins(self.s.f.budget - total_cost))).color(pal().muted));
        });
        ui.separator();
        let mut select = None;
        let mut track = None;
        egui::ScrollArea::both().auto_shrink(false).show(ui, |ui| {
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
                    ui.label(RichText::new(coins(*buy)).color(pal().info));
                    ui.label(coins(qty * buy));
                    ui.label(RichText::new(coins(*sell)).color(pal().info));
                    ui.label(RichText::new(coins(*profit)).color(pal().good));
                    if btn(ui, "I placed it - track").clicked() {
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
            self.forge.selected = None;
        }
        if let Some((id, amount, price)) = track {
            self.s.orders.push(TrackedOrder { id, kind: OrderKind::Buy, price, amount, placed_unix: now_unix() });
        }
    }

    fn info_tab(&self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            ui.heading("How Bazaar flipping works");
            ui.add_space(6.0);
            let p = |ui: &mut egui::Ui, t: &str| {
                ui.label(t);
                ui.add_space(4.0);
            };
            ui.label(RichText::new("Order flipping (the Order Flips tab)").strong().color(pal().gold));
            p(ui, "1. Place a BUY ORDER 0.1 coins above the current highest buy order. Players who insta-sell fill it.");
            p(ui, "2. When it fills, claim the items and place a SELL OFFER 0.1 coins below the cheapest sell offer. Players who insta-buy fill it.");
            p(ui, "3. Your profit is the gap between the two prices, minus the Bazaar tax on the sale.");
            ui.add_space(6.0);
            ui.label(RichText::new("NPC flipping (the NPC Flips tab)").strong().color(pal().gold));
            p(ui, "Buy items on the Bazaar for less than an NPC pays for them, then sell them to any NPC. NPCs take at most 500M coins of items from you per day.");
            ui.add_space(6.0);
            ui.label(RichText::new("Crafting (the Golemforge tab)").strong().color(pal().gold));
            p(ui, "Buy ingots on the Bazaar and Golemhearts on the Auction House, have Golemsmith Gertrude craft them, then sell the result. Click a craft for its shopping list. Golemheart prices come from scanning the whole Auction House, so scan again before you buy if they're old.");
            ui.add_space(6.0);
            ui.label(RichText::new("Bazaar rules (Hypixel SkyBlock Wiki, Nov 2026)").strong().color(pal().gold));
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
            ui.label(RichText::new("Reading the numbers").strong().color(pal().gold));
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
                    self.data_version += 1;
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
                Msg::Items(Ok(items)) => {
                    self.items = items;
                    self.data_version += 1;
                }
                Msg::Items(Err(e)) => self.error = Some(format!("item names: {e}")),
                Msg::Mayor(Ok(m)) => self.mayor = Some(m),
                Msg::Mayor(Err(_)) => {}
                Msg::AuctionProgress(done, total) => self.forge.scanning = Some((done, total)),
                Msg::Auctions(r) => {
                    self.auctions_done(r);
                    self.data_version += 1;
                }
            }
        }
    }
}

fn book(ui: &mut egui::Ui, id: &str, title: &str, entries: &[BookEntry], color: Color32) {
    ui.label(RichText::new(title).color(color));
    egui::Grid::new(id).num_columns(3).spacing([8.0, 2.0]).show(ui, |ui| {
        ui.label(RichText::new("Price").small().color(pal().muted));
        ui.label(RichText::new("Amount").small().color(pal().muted));
        ui.label(RichText::new("#").small().color(pal().muted));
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
    painter.rect_filled(rect, if pal().glass() { 12.0 } else { 0.0 }, ui.visuals().extreme_bg_color);
    let weak = pal().muted;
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
    painter.add(egui::Shape::line(sell, Stroke::new(2.0_f32, pal().bad)));
    painter.add(egui::Shape::line(buy, Stroke::new(2.0_f32, pal().good)));
    let f = FontId::proportional(11.0);
    painter.text(Pos2::new(l, rect.top() + 3.0), Align2::LEFT_TOP, coins(hi), f.clone(), weak);
    painter.text(Pos2::new(l, rect.bottom() - 3.0), Align2::LEFT_BOTTOM, coins(lo), f.clone(), weak);
    painter.text(Pos2::new(r, rect.top() + 3.0), Align2::RIGHT_TOP, "— sell offer", f.clone(), pal().bad);
    painter.text(Pos2::new(r, rect.bottom() - 3.0), Align2::RIGHT_BOTTOM, "— buy order", f.clone(), pal().good);
    painter.text(
        Pos2::new(rect.center().x, rect.bottom() - 3.0),
        Align2::CENTER_BOTTOM,
        format!("last {}", duration_str((t1 - t0) / 3600.0)),
        f,
        weak,
    );
}

/// Quick start, soft landing.
fn ease(t: f32) -> f32 {
    1.0 - (1.0 - t.clamp(0.0, 1.0)).powi(4)
}

impl App {
    fn tab_body(&mut self, ui: &mut egui::Ui) {
        if self.snapshot.is_none() && !matches!(self.s.tab, Tab::Info | Tab::Orders) {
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
            Tab::Flips => self.draw_table(ui, 0, &[
                "Item", "Buy order @", "Sell offer @", "Profit/item", "ROI", "Sales/hour",
                "Coins/hour", "Competition", "You can buy", "Budget profit", "Risk",
            ]),
            Tab::Npc if self.items.is_empty() => {
                ui.label("Loading NPC prices...");
            }
            Tab::Npc => self.draw_table(ui, 1, &[
                "Item", "NPC pays", "Insta-buy @", "Profit (insta)", "Buy order @",
                "Profit (order)", "Sales/hour", "Coins/hour", "Max / day",
            ]),
            Tab::Watchlist if self.s.favorites.is_empty() => {
                ui.label("Your watchlist is empty. Click the ☆ next to any item to add it.");
            }
            Tab::Watchlist => self.draw_table(ui, 2, &[
                "Item", "Buy order @", "Sell offer @", "Profit/item", "ROI", "Sales/hour",
                "Coins/hour", "Competition", "Risk",
            ]),
            Tab::Forge => self.forge_tab(ui),
            Tab::Planner => self.planner_tab(ui),
            Tab::Orders => self.orders_tab(ui),
            Tab::Info => self.info_tab(ui),
            Tab::Auction => {}
        }
    }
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
        ctx.request_repaint_after(Duration::from_secs(1));

        let screen = ctx.screen_rect();
        egui::CentralPanel::default().frame(egui::Frame::NONE).show(ctx, |ui| {
            theme::paint_backdrop(ctx, ui.painter(), screen);
            // One window leaves to the side while the other follows it in.
            let mut t = 1.0;
            if let Some(t0) = self.slide {
                t = (t0.elapsed().as_secs_f32() / 0.52).min(1.0);
                if t >= 1.0 {
                    self.slide = None;
                } else {
                    ctx.request_repaint();
                }
            }
            let gone = screen.width() * ease(t);
            let left = screen.width() - gone;
            if t < 1.0 || self.in_menu {
                let x = if self.in_menu { -left } else { -gone };
                self.menu_page(ui, screen.translate(Vec2::new(x, 0.0)));
            }
            // Checked again: a click on the menu starts the slide next frame.
            if t < 1.0 || (!self.in_menu && self.slide.is_none()) {
                let x = if self.in_menu { gone } else { left };
                self.tool_page(ui, screen.translate(Vec2::new(x, 0.0)));
            }
        });
        if !self.in_menu && ctx.input(|i| i.key_pressed(egui::Key::Escape)) && ctx.memory(|m| m.focused().is_none()) {
            if self.selected.take().is_none() && self.forge.selected.take().is_none() {
                self.open_menu();
            }
        }
        // Keep the bubbles drifting, but only while they're on show.
        if self.in_menu && self.s.look == Look::Apple && ctx.input(|i| i.focused) {
            ctx.request_repaint_after(Duration::from_millis(33));
        }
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
            .with_title("Coinforge")
            // The old name keeps saved settings, watchlists and orders where they are.
            .with_app_id("Bazaar Flipper")
            .with_icon(scene::icon())
            .with_inner_size([1450.0, 860.0])
            .with_min_inner_size([1080.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native("Coinforge", options, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}

/// Item counts: whole numbers, abbreviated when large.
fn qty(v: f64) -> String {
    if v >= 1e4 {
        coins(v)
    } else {
        format!("{:.0}", v)
    }
}
