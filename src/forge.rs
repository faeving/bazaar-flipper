//! Golemforge: buy materials, have Golemsmith Gertrude craft them, sell the result.
//!
//! Recipes are from SkyBlock 0.28 (Dec 2026), checked against the NotEnoughUpdates item repo and the wiki.
//! * Ingots and engines trade on the Bazaar. Golemhearts, chambers, lanterns, hats and pets sell on the
//!   Auction House, so those prices come from scanning its Buy It Now listings.
//! * Auction fees: 1% to list (2% from 10M, 2.5% above 100M) plus 1% when claiming over 1M coins.

use crate::theme::{self, btn, check, choose, main_btn, pal};
use crate::{api, coins, http, margin_color, now_unix, qty, App, Msg, Product};
use eframe::egui::{self, Color32, RichText, Sense, TextureHandle, TextureOptions, Vec2};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::Sender;
use std::sync::Mutex;

const HEART: &str = "GOLEMHEART";
const CHAMBER: &str = "GOLEMHEART_CHAMBER";
/// Scans older than this are redone when the tab is opened.
const STALE_SECS: u64 = 15 * 60;

pub struct Recipe {
    pub id: &'static str,
    pub name: &'static str,
    hearts: usize,
    mats: &'static [(&'static str, usize)],
    color: u32,
    /// Sprite size.
    size: f32,
    /// Sources disagree on the cost: some say 1 chamber, others 1 full heart (used here).
    disputed: bool,
}

const CU: u32 = 0xd9783a;
const FE: u32 = 0xc9d2d9;
const AU: u32 = 0xf6c100;

const fn r(id: &'static str, name: &'static str, hearts: usize, mats: &'static [(&'static str, usize)], color: u32, size: f32, disputed: bool) -> Recipe {
    Recipe { id, name, hearts, mats, color, size, disputed }
}

pub const RECIPES: &[Recipe] = &[
    r("SMALL_COPPER_ENGINE", "Small Copper Engine", 2, &[("COPPER_INGOT", 256)], CU, 2.0, false),
    r("MEDIUM_COPPER_ENGINE", "Medium Copper Engine", 4, &[("ENCHANTED_COPPER_INGOT", 8)], CU, 3.0, false),
    r("LARGE_COPPER_ENGINE", "Large Copper Engine", 8, &[("ENCHANTED_COPPER_INGOT", 16)], CU, 4.0, false),
    r("GIANT_COPPER_ENGINE", "Giant Copper Engine", 16, &[("ENCHANTED_COPPER_INGOT", 32)], CU, 5.0, false),
    r("SMALL_IRON_ENGINE", "Small Iron Engine", 2, &[("IRON_INGOT", 256)], FE, 2.0, false),
    r("MEDIUM_IRON_ENGINE", "Medium Iron Engine", 4, &[("ENCHANTED_IRON", 8)], FE, 3.0, false),
    r("LARGE_IRON_ENGINE", "Large Iron Engine", 8, &[("ENCHANTED_IRON", 16)], FE, 4.0, false),
    r("GIANT_IRON_ENGINE", "Giant Iron Engine", 16, &[("ENCHANTED_IRON", 32)], FE, 5.0, false),
    r(HEART, "Reassembled Golemheart", 0, &[(CHAMBER, 9)], 0xe0392e, 4.0, false),
    r("LANTERN", "Golemheart Lantern", 3, &[("COPPER_INGOT", 64), ("IRON_INGOT", 64), ("GOLD_INGOT", 64)], AU, 4.0, false),
    r("GOLEM_HAT", "Golem Hat", 1, &[("ENCHANTED_IRON", 5), ("ENCHANTED_COPPER_INGOT", 5), ("ENCHANTED_GOLD", 5)], AU, 4.0, false),
    r("PET_COPPER_GOLEM", "Copper Golem Pet (Common)", 1, &[("COPPER_INGOT", 64)], CU, 4.0, true),
    r("PET_IRON_GOLEM", "Iron Golem Pet (Common)", 1, &[("IRON_INGOT", 64)], FE, 4.0, true),
];

fn mat_name(id: &str) -> &'static str {
    match id {
        HEART => "Reassembled Golemheart",
        CHAMBER => "Golemheart Chamber",
        "COPPER_INGOT" => "Copper Ingot",
        "IRON_INGOT" => "Iron Ingot",
        "GOLD_INGOT" => "Gold Ingot",
        "ENCHANTED_COPPER_INGOT" => "Enchanted Copper Ingot",
        "ENCHANTED_IRON" => "Enchanted Iron Ingot",
        "ENCHANTED_GOLD" => "Enchanted Gold Ingot",
        _ => "Item",
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq)]
pub enum Trade {
    /// Buy order +0.1 / sell offer -0.1.
    Order,
    Insta,
}

/// Saved choices for the Golemforge tab.
#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct ForgeOpts {
    make: usize,
    buy: Trade,
    sell: Trade,
    own_hearts: bool,
    bazaar_only: bool,
}

impl Default for ForgeOpts {
    fn default() -> Self {
        Self { make: 1, buy: Trade::Order, sell: Trade::Order, own_hearts: false, bazaar_only: false }
    }
}

// ======================= Auction House scan =======================

#[derive(Clone, Debug, PartialEq)]
pub struct Listing {
    /// Price of one item in the stack.
    unit: f64,
    count: usize,
    uuid: String,
}

#[derive(Clone, Default)]
pub struct Auctions {
    unix: u64,
    lists: HashMap<String, Vec<Listing>>,
    failed: usize,
}

#[derive(Deserialize)]
struct ApiAuctions {
    #[serde(default)]
    success: bool,
    #[serde(rename = "totalPages", default)]
    total_pages: usize,
    #[serde(default)]
    auctions: Vec<ApiAuction>,
}

#[derive(Deserialize)]
struct ApiAuction {
    uuid: String,
    #[serde(default)]
    item_name: String,
    #[serde(default)]
    tier: String,
    #[serde(default)]
    starting_bid: f64,
    #[serde(default)]
    bin: bool,
    #[serde(default)]
    claimed: bool,
    #[serde(default)]
    end: u64,
    item_bytes: Option<ItemBytes>,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ItemBytes {
    Text(String),
    Wrapped { data: String },
}

/// Which Golemforge item an auction is for, if any.
fn auction_id(name: &str, tier: &str) -> Option<&'static str> {
    let name = crate::strip_codes(name);
    let name = name.trim();
    if name == "Golemheart Chamber" {
        return Some(CHAMBER);
    }
    if let Some(r) = RECIPES.iter().find(|r| !r.disputed && r.name == name) {
        return Some(r.id);
    }
    // Pets are named "[Lvl 1] Copper Golem"
    let pet = name.strip_prefix("[Lvl ")?.split_once("] ")?.1;
    match (tier, pet) {
        ("COMMON", "Copper Golem") => Some("PET_COPPER_GOLEM"),
        ("COMMON", "Iron Golem") => Some("PET_IRON_GOLEM"),
        _ => None,
    }
}

/// Stack size, read from the item's gzipped NBT data. Only the "Count" tag matters here.
fn stack_size(item: &ItemBytes) -> Option<usize> {
    use base64::Engine;
    let (ItemBytes::Text(b64) | ItemBytes::Wrapped { data: b64 }) = item;
    let raw = base64::engine::general_purpose::STANDARD.decode(b64).ok()?;
    let mut nbt = Vec::new();
    flate2::read::GzDecoder::new(&raw[..]).take(1 << 20).read_to_end(&mut nbt).ok()?;
    let at = nbt.windows(8).position(|w| matches!(w[0], 1 | 3) && w[1] == 0 && w[2] == 5 && w[3..8].eq_ignore_ascii_case(b"count"))?;
    let v = &nbt[at + 8..];
    match nbt[at] {
        1 => v.first().map(|b| *b as usize),
        _ => v.get(..4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) as usize),
    }
    .filter(|n| *n > 0)
}

fn keep_listings(page: ApiAuctions, now_ms: u64, seen: &mut HashSet<String>, lists: &mut HashMap<String, Vec<Listing>>) {
    for a in page.auctions {
        if !a.bin || a.claimed || (a.end > 0 && a.end < now_ms) {
            continue;
        }
        let Some(id) = auction_id(&a.item_name, &a.tier) else { continue };
        let Some(count) = a.item_bytes.as_ref().and_then(stack_size) else { continue };
        if seen.insert(a.uuid.clone()) {
            lists.entry(id.into()).or_default().push(Listing { unit: a.starting_bid / count as f64, count, uuid: a.uuid });
        }
    }
}

/// Reads every Auction House page, a few at a time, and keeps the Golemforge items.
pub fn scan(tx: &Sender<Msg>, ctx: &egui::Context) -> Result<Auctions, String> {
    let client = http()?;
    let page = |n: usize| -> Result<ApiAuctions, String> {
        let p: ApiAuctions = client
            .get(api(&format!("skyblock/auctions?page={n}")))
            .send()
            .and_then(|r| r.error_for_status())
            .and_then(|r| r.json())
            .map_err(|e| e.to_string())?;
        if p.success { Ok(p) } else { Err("Hypixel said no".into()) }
    };
    let now_ms = now_unix() * 1000;
    let first = page(0)?;
    let total = first.total_pages.max(1);
    let (mut seen, mut lists) = (HashSet::new(), HashMap::new());
    keep_listings(first, now_ms, &mut seen, &mut lists);
    let found = Mutex::new((seen, lists));
    let (next, done, failed) = (AtomicUsize::new(1), AtomicUsize::new(1), AtomicUsize::new(0));
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| loop {
                let n = next.fetch_add(1, Ordering::Relaxed);
                if n >= total {
                    break;
                }
                match page(n) {
                    Ok(p) => {
                        let mut f = found.lock().unwrap();
                        let (seen, lists) = &mut *f;
                        keep_listings(p, now_ms, seen, lists);
                    }
                    Err(_) => {
                        failed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                let _ = tx.send(Msg::AuctionProgress(done.fetch_add(1, Ordering::Relaxed) + 1, total));
                ctx.request_repaint();
            });
        }
    });
    let failed = failed.into_inner();
    if failed * 5 > total {
        return Err(format!("{failed} of {total} pages didn't load"));
    }
    let mut lists = found.into_inner().unwrap().1;
    for l in lists.values_mut() {
        l.sort_by(|a, b| a.unit.total_cmp(&b.unit));
        l.truncate(400);
    }
    Ok(Auctions { unix: now_unix(), lists, failed })
}

// ======================= Maths =======================

/// Where one line of the shopping list comes from.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Source {
    BuyOrder,
    InstaBuy,
    Auction,
    Own,
}

struct Line {
    id: &'static str,
    n: usize,
    source: Source,
    each: Option<f64>,
    /// None when there isn't enough for sale.
    cost: Option<f64>,
    /// Auctions to buy, and how many items to use from each.
    picks: Vec<(Listing, usize)>,
}

pub struct Craft {
    pub recipe: &'static Recipe,
    lines: Vec<Line>,
    pub on_bazaar: bool,
    pub cost_each: Option<f64>,
    /// Coins after tax or fees, per item.
    pub net: Option<f64>,
    pub profit: Option<f64>,
    list_price: Option<f64>,
    used_offer: bool,
    offer_net: Option<f64>,
    insta_net: Option<f64>,
    per_day: f64,
    listed: usize,
    /// (text, serious)
    flags: Vec<(&'static str, bool)>,
}

impl Craft {
    pub fn risky(&self) -> bool {
        self.flags.iter().any(|f| f.1)
    }

    fn place(&self) -> &'static str {
        if self.on_bazaar { "Bazaar" } else { "Auction House" }
    }
}

pub struct Market<'a> {
    pub products: &'a HashMap<String, Product>,
    pub auctions: Option<&'a Auctions>,
    /// Bazaar tax as a fraction.
    pub tax: f64,
    /// 4 when Mayor Derpy is in office.
    pub claim_mult: f64,
}

fn round1(v: f64) -> f64 {
    (v * 10.0).round() / 10.0
}

/// Total for taking `n` items straight out of an order book.
fn walk(book: &[crate::BookEntry], n: usize) -> Option<f64> {
    let (mut left, mut sum) = (n as f64, 0.0);
    for e in book {
        let k = left.min(e.amount as f64);
        sum += k * e.price;
        left -= k;
        if left <= 0.0 {
            return Some(sum);
        }
    }
    None
}

impl<'a> Market<'a> {
    /// The `n` cheapest single items on the Auction House.
    fn cheapest(&self, id: &str, n: usize) -> Vec<&'a Listing> {
        self.auctions.and_then(|a| a.lists.get(id)).into_iter().flatten().flat_map(|l| std::iter::repeat_n(l, l.count)).take(n).collect()
    }

    fn auction_line(id: &'static str, n: usize, items: &[&Listing]) -> Line {
        let mut picks: Vec<(Listing, usize)> = Vec::new();
        for l in items {
            match picks.iter_mut().find(|p| p.0.uuid == l.uuid) {
                Some(p) => p.1 += 1,
                None => picks.push(((*l).clone(), 1)),
            }
        }
        let cost = (items.len() == n).then(|| items.iter().map(|l| l.unit).sum());
        Line { id, n, source: Source::Auction, each: items.first().map(|l| l.unit), cost, picks }
    }

    fn material(&self, id: &'static str, n: usize, buy: Trade) -> Line {
        let Some(p) = self.products.get(id) else {
            return Self::auction_line(id, n, &self.cheapest(id, n));
        };
        if let (Trade::Order, Some(top)) = (buy, p.top_buy) {
            let each = round1(top + 0.1);
            return Line { id, n, source: Source::BuyOrder, each: Some(each), cost: Some(each * n as f64), picks: vec![] };
        }
        let cost = walk(&p.sell_book, n);
        Line { id, n, source: Source::InstaBuy, each: cost.map(|c| c / n as f64), cost, picks: vec![] }
    }

    /// Cheapest mix of ready-made hearts and sets of 9 chambers.
    fn hearts(&self, n: usize, opts: &ForgeOpts) -> Vec<Line> {
        if opts.own_hearts {
            return vec![Line { id: HEART, n, source: Source::Own, each: Some(0.0), cost: Some(0.0), picks: vec![] }];
        }
        if self.products.contains_key(HEART) {
            return vec![self.material(HEART, n, opts.buy)];
        }
        let (whole, parts) = (self.cheapest(HEART, n), self.cheapest(CHAMBER, n * 9));
        let mut sets = parts.chunks_exact(9).peekable();
        let (mut used, mut chambers) = (0, Vec::new());
        while used + chambers.len() / 9 < n {
            let heart = whole.get(used).map_or(f64::INFINITY, |l| l.unit);
            let set = sets.peek().map_or(f64::INFINITY, |s| s.iter().map(|l| l.unit).sum());
            if set < heart {
                chambers.extend_from_slice(sets.next().unwrap());
            } else if heart.is_finite() {
                used += 1;
            } else {
                break;
            }
        }
        let missing = n - used - chambers.len() / 9;
        let mut out = Vec::new();
        if used > 0 {
            out.push(Self::auction_line(HEART, used, &whole[..used]));
        }
        if !chambers.is_empty() {
            out.push(Self::auction_line(CHAMBER, chambers.len(), &chambers));
        }
        if missing > 0 {
            out.push(Line { id: HEART, n: missing, source: Source::Auction, each: None, cost: None, picks: vec![] });
        }
        out
    }

    /// What you keep from a Buy It Now sale.
    fn auction_net(&self, price: f64) -> f64 {
        let list = price * if price > 100e6 { 0.025 } else if price >= 10e6 { 0.02 } else { 0.01 };
        // The claim tax never takes the payout below 1M.
        let claim = if price > 1e6 { (price * 0.01 * self.claim_mult).min(price - 1e6) } else { 0.0 };
        price - list - claim
    }

    pub fn craft(&self, recipe: &'static Recipe, opts: &ForgeOpts) -> Craft {
        let n = opts.make.max(1);
        let mut lines = if recipe.hearts > 0 { self.hearts(recipe.hearts * n, opts) } else { vec![] };
        lines.extend(recipe.mats.iter().map(|&(id, k)| self.material(id, k * n, opts.buy)));
        let cost_each = lines.iter().map(|l| l.cost).sum::<Option<f64>>().map(|c| c / n as f64);

        let mut c = Craft {
            recipe, lines, on_bazaar: false, cost_each, net: None, profit: None, list_price: None, used_offer: false,
            offer_net: None, insta_net: None, per_day: 0.0, listed: 0, flags: vec![],
        };
        if let Some(p) = self.products.get(recipe.id) {
            c.on_bazaar = true;
            c.insta_net = walk(&p.buy_book, n).map(|g| g * (1.0 - self.tax) / n as f64);
            let offer = p.top_sell.map(|s| round1(s - 0.1));
            c.offer_net = offer.map(|o| o * (1.0 - self.tax));
            c.used_offer = opts.sell == Trade::Order && offer.is_some();
            if opts.sell == Trade::Order && offer.is_none() {
                c.flags.push(("Nobody is selling, using insta-sell", false));
            }
            (c.net, c.list_price) = if c.used_offer { (c.offer_net, offer) } else { (c.insta_net, p.top_buy) };
            c.per_day = if c.used_offer { p.week_insta_buys } else { p.week_insta_sells } as f64 / 7.0;
            if c.per_day < (n as f64).max(3.0) {
                c.flags.push(("Sells slowly", true));
            }
            if c.used_offer && matches!((p.top_buy, p.top_sell), (Some(b), Some(s)) if s > b * 2.5) {
                c.flags.push(("Offer price looks fake", true));
            }
        } else if let Some(l) = self.auctions.and_then(|a| a.lists.get(recipe.id)) {
            c.listed = l.len();
            let price = (l[0].unit.floor() - 1.0).max(1.0);
            c.list_price = Some(price);
            c.net = Some(self.auction_net(price));
            if l.len() < 3 {
                c.flags.push(("Few listings", true));
            }
        }
        if recipe.disputed {
            c.flags.push(("Check cost in game", false));
        }
        c.profit = c.net.zip(c.cost_each).map(|(a, b)| a - b);
        c
    }

    /// Every craft, best first; risky ones and those without a price sink.
    pub fn crafts(&self, opts: &ForgeOpts) -> Vec<Craft> {
        let mut all: Vec<Craft> = RECIPES.iter().map(|r| self.craft(r, opts)).filter(|c| !opts.bazaar_only || c.on_bazaar).collect();
        all.sort_by(|a, b| {
            (a.profit.is_none(), a.risky()).cmp(&(b.profit.is_none(), b.risky())).then(b.profit.unwrap_or(0.0).total_cmp(&a.profit.unwrap_or(0.0)))
        });
        all
    }
}

// ======================= Screen =======================

/// State of the Golemforge tab that isn't saved.
#[derive(Default)]
pub struct ForgeState {
    auctions: Option<Auctions>,
    pub scanning: Option<(usize, usize)>,
    error: Option<String>,
    pub selected: Option<&'static str>,
    sprites: HashMap<&'static str, TextureHandle>,
}

fn plus(v: f64) -> String {
    if v > 0.0 { format!("+{}", coins(v)) } else { coins(v) }
}

/// Small outlined label. One widget, so a row of them wraps cleanly.
fn tag(ui: &mut egui::Ui, text: &str, color: Color32) {
    let font = egui::TextStyle::Small.resolve(ui.style());
    let galley = ui.painter().layout_no_wrap(text.to_string(), font, color);
    let (rect, _) = ui.allocate_exact_size(galley.size() + Vec2::new(13.0, 2.0), Sense::hover());
    let round = if pal().glass() { rect.height() / 2.0 } else { 0.0 };
    ui.painter().rect_stroke(rect, round, egui::Stroke::new(1.0_f32, color.gamma_multiply(0.6)), egui::StrokeKind::Inside);
    ui.painter().galley(rect.min + Vec2::new(6.5, 1.0), galley, color);
}

impl App {
    pub fn scan_auctions(&mut self, ctx: &egui::Context) {
        if self.forge.scanning.is_some() {
            return;
        }
        self.forge.scanning = Some((0, 0));
        self.forge.error = None;
        let (tx, ctx2) = (self.tx.clone(), ctx.clone());
        self.spawn(ctx, move || Msg::Auctions(scan(&tx, &ctx2)));
    }

    /// Scan when the tab opens, if there's no recent one.
    pub fn scan_if_stale(&mut self, ctx: &egui::Context) {
        if self.forge.auctions.as_ref().is_none_or(|a| now_unix().saturating_sub(a.unix) > STALE_SECS) {
            self.scan_auctions(ctx);
        }
    }

    pub fn auctions_done(&mut self, r: Result<Auctions, String>) {
        self.forge.scanning = None;
        match r {
            Ok(a) => self.forge.auctions = Some(a),
            Err(e) => self.forge.error = Some(e),
        }
    }

    pub fn crafts(&self) -> Vec<Craft> {
        let Some(snap) = &self.snapshot else { return vec![] };
        let claim_mult = if self.s.f.use_mayor_tax { self.mayor.as_ref().map_or(1.0, |m| m.tax_mult) } else { 1.0 };
        Market { products: &snap.products, auctions: self.forge.auctions.as_ref(), tax: self.tax() / 100.0, claim_mult }.crafts(&self.s.forge)
    }

    fn no_price_reason(&self, c: &Craft) -> String {
        if self.forge.auctions.is_none() && (!c.on_bazaar || c.lines.iter().any(|l| l.source == Source::Auction)) {
            return "Needs an Auction House scan".into();
        }
        match c.lines.iter().find(|l| l.cost.is_none()) {
            Some(l) => format!("Not enough {}s for sale", mat_name(l.id)),
            None => "No sale price right now".into(),
        }
    }

    pub fn forge_tab(&mut self, ui: &mut egui::Ui) {
        let p = pal();
        let crafts = self.crafts();
        theme::pane().show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.horizontal_wrapped(|ui| {
                let o = &mut self.s.forge;
                ui.label("Make");
                ui.add(egui::DragValue::new(&mut o.make).range(1..=100).speed(0.1));
                ui.separator();
                ui.label("Buy ingots");
                choose(ui, &mut o.buy, &[(Trade::Order, "Top order +0.1"), (Trade::Insta, "Insta-buy")]);
                ui.separator();
                ui.label("Sell");
                choose(ui, &mut o.sell, &[(Trade::Order, "Best offer -0.1"), (Trade::Insta, "Insta-sell")]);
                ui.separator();
                check(ui, &mut o.own_hearts, "I have the hearts").on_hover_text("Counts Golemhearts as free, for when you mined your own");
                check(ui, &mut o.bazaar_only, "Bazaar sellers only");
            });
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                let label = match self.forge.scanning {
                    Some((d, t)) if t > 0 => format!("Scanning {d} / {t}"),
                    Some(_) => "Scanning...".into(),
                    None => "Scan Auction House".to_string(),
                };
                let busy = self.forge.scanning.is_some();
                if ui.add_enabled_ui(!busy, |ui| main_btn(ui, label)).inner.clicked() {
                    let ctx = ui.ctx().clone();
                    self.scan_auctions(&ctx);
                }
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.y = 1.0;
                    match crafts.iter().find(|c| !c.risky() && c.profit.is_some_and(|v| v > 0.0)) {
                        Some(c) => {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing.x = 5.0;
                                ui.label(format!("Best craft: {}, about", c.recipe.name));
                                ui.label(RichText::new(plus(c.profit.unwrap())).color(p.good));
                                ui.label(format!("profit each on the {}.", c.place()));
                            });
                        }
                        None if crafts.iter().any(|c| c.profit.is_some()) => {
                            ui.label("Nothing here is worth crafting right now. Every craft loses coins or barely sells.");
                        }
                        None => {
                            ui.label("No prices yet.");
                        }
                    }
                    let note = if let Some(e) = &self.forge.error {
                        RichText::new(format!("The scan failed: {e}")).color(p.bad)
                    } else if let Some(a) = &self.forge.auctions {
                        let age = now_unix().saturating_sub(a.unix) / 60;
                        let mut t = if age < 1 { "Auction House prices are fresh.".to_string() } else { format!("Auction House prices are {age} min old.") };
                        if a.failed > 0 {
                            t += &format!(" {} pages didn't load.", a.failed);
                        }
                        RichText::new(t).color(if age > 15 { p.warn } else { p.muted })
                    } else {
                        RichText::new("Golemhearts only sell on the Auction House, so those need a scan.").color(p.muted)
                    };
                    ui.label(note.small());
                });
            });
        });
        ui.add_space(4.0);

        egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            let gap = 12.0;
            let width = ui.available_width() - 6.0;
            let cols = ((width + gap) / (250.0 + gap)).floor().max(1.0);
            let w = (width - gap * (cols - 1.0)) / cols;
            for row in crafts.chunks(cols as usize) {
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = gap;
                    for c in row {
                        self.craft_card(ui, c, w);
                    }
                });
                ui.add_space(gap - 6.0);
            }
        });
    }

    fn craft_card(&mut self, ui: &mut egui::Ui, c: &Craft, w: f32) {
        let p = pal();
        let r = c.recipe;
        let size = Vec2::new(w, 236.0);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
        if !ui.is_rect_visible(rect) {
            return;
        }
        let on = self.forge.selected == Some(r.id);
        let hover = ui.ctx().animate_bool_with_time(resp.id, resp.hovered() || on, 0.14);
        let shape = rect.expand(if p.glass() { hover * 2.5 } else { 0.0 });
        let round = if p.glass() { 20.0 } else { 0.0 };
        ui.painter().rect_filled(shape, round, if p.glass() { p.pane_fill() } else { p.face });
        if p.glass() {
            ui.painter().rect_stroke(shape, round, egui::Stroke::new(1.0_f32, if p.dark { Color32::from_rgba_premultiplied(46, 46, 46, 46) } else { Color32::from_rgba_premultiplied(200, 200, 200, 200) }), egui::StrokeKind::Inside);
        } else {
            theme::bevel(ui.painter(), rect, true);
        }
        if hover > 0.0 {
            ui.painter().rect_stroke(shape, round, egui::Stroke::new(2.5_f32 * hover, p.acc), egui::StrokeKind::Inside);
        }

        // Sprite, standing on the bottom of the picture area
        let ctx = ui.ctx().clone();
        let tex = self.forge.sprites.entry(r.id).or_insert_with(|| ctx.load_texture(r.id, crate::scene::sprite(r.id, r.color), TextureOptions::NEAREST));
        let s = tex.size_vec2() * r.size;
        let at = egui::Rect::from_min_size(egui::pos2(rect.center().x - s.x / 2.0, rect.top() + 74.0 - s.y), s);
        if !p.glass() {
            let pic = egui::Rect::from_min_max(rect.min + Vec2::splat(8.0), egui::pos2(rect.right() - 8.0, rect.top() + 80.0));
            ui.painter().rect_filled(pic, 0.0, if p.dark { Color32::from_rgb(0x14, 0x1a, 0x3a) } else { Color32::from_rgb(0x4f, 0xb3, 0xae) });
            theme::bevel(ui.painter(), pic, false);
        }
        ui.painter().image(tex.id(), at, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), Color32::WHITE);

        let inner = egui::Rect::from_min_max(egui::pos2(rect.left() + 15.0, rect.top() + 86.0), rect.max - Vec2::new(15.0, 8.0));
        let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(inner).layout(egui::Layout::top_down(egui::Align::Min)));
        let ui = &mut ui;
        ui.spacing_mut().item_spacing = Vec2::new(4.0, 3.0);
        ui.spacing_mut().interact_size.y = 18.0;
        let text = |t: RichText| egui::Label::new(t).selectable(false).truncate();
        ui.add(text(RichText::new(r.name).size(egui::TextStyle::Body.resolve(ui.style()).size + 1.5)));
        for (k, v) in [("Costs to make", c.cost_each), ("You get after tax", c.net)] {
            ui.horizontal(|ui| {
                ui.add(text(RichText::new(k).color(p.muted)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.add(text(RichText::new(v.map_or("-".into(), coins)))));
            });
        }
        match c.profit {
            Some(v) => ui.add(text(RichText::new(format!("{} each", plus(v))).size(20.0).color(margin_color(v)))),
            None => ui.add(text(RichText::new(self.no_price_reason(c)).color(p.muted))),
        };
        ui.horizontal_wrapped(|ui| {
            tag(ui, c.place(), p.info);
            for (t, bad) in &c.flags {
                tag(ui, t, if *bad { p.bad } else { p.warn });
            }
        });
        if resp.clicked() {
            self.forge.selected = if on { None } else { Some(r.id) };
        }
    }

    /// Shopping list for the selected craft, shown in the side panel.
    pub fn craft_detail(&mut self, ui: &mut egui::Ui, id: &'static str) {
        let p = pal();
        let Some(c) = self.crafts_all().into_iter().find(|c| c.recipe.id == id) else { return };
        let n = self.s.forge.make.max(1);
        ui.spacing_mut().interact_size.y = 20.0;
        ui.horizontal(|ui| {
            ui.heading(if n > 1 { format!("{n}x {}", c.recipe.name) } else { c.recipe.name.into() });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if btn(ui, "✖").on_hover_text("Close").clicked() {
                    self.forge.selected = None;
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            tag(ui, &format!("Sells on the {}", c.place()), p.info);
            for (t, bad) in &c.flags {
                tag(ui, t, if *bad { p.bad } else { p.warn });
            }
        });
        ui.separator();
        egui::Grid::new("craft_sum").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
            let k = n as f64;
            ui.label("Total cost");
            ui.label(c.cost_each.map_or("-".into(), |v| coins(v * k)));
            ui.end_row();
            ui.label("You get after tax");
            ui.label(c.net.map_or("-".into(), |v| coins(v * k)));
            ui.end_row();
            ui.label("Profit");
            ui.label(match c.profit.zip(c.cost_each) {
                Some((v, cost)) => RichText::new(format!("{} ({:.1}%)", plus(v * k), v / cost.max(1.0) * 100.0)).color(margin_color(v)),
                None => RichText::new(self.no_price_reason(&c)).color(p.muted),
            });
            ui.end_row();
            if c.on_bazaar {
                ui.label("Sold per day");
                ui.label(format!("{:.0}", c.per_day));
            } else {
                ui.label("Listed right now");
                ui.label(c.listed.to_string());
            }
            ui.end_row();
        });
        ui.separator();

        let mut step = 1;
        let mut title = |ui: &mut egui::Ui, t: &str| {
            ui.add_space(4.0);
            ui.label(RichText::new(format!("{step}. {t}")).color(p.gold));
            step += 1;
        };
        title(ui, "Buy these");
        for l in &c.lines {
            ui.horizontal(|ui| {
                ui.label(format!("{}x {}", qty(l.n as f64), mat_name(l.id)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| match l.cost {
                    Some(v) => ui.label(coins(v)),
                    None => ui.label(RichText::new("not enough for sale").color(p.bad)),
                });
            });
            ui.horizontal(|ui| {
                ui.add_space(14.0);
                let how = match l.source {
                    Source::BuyOrder => "Bazaar buy order at",
                    Source::InstaBuy => "Bazaar insta-buy, about",
                    Source::Auction => "Auction House, from",
                    Source::Own => "You already have these",
                };
                ui.label(RichText::new(how).color(p.muted));
                if let (Some(e), true) = (l.each, l.source != Source::Own) {
                    if l.source == Source::BuyOrder {
                        copy_btn(ui, &format!("{e:.1}"), &format!("{e:.1}"));
                    } else {
                        ui.label(RichText::new(format!("{} each", coins(e))).color(p.muted));
                    }
                }
            });
            for (a, take) in l.picks.iter().take(4) {
                ui.horizontal(|ui| {
                    ui.add_space(14.0);
                    copy_btn(ui, "Copy /viewauction", &format!("/viewauction {}", a.uuid));
                    let what = if *take < a.count {
                        format!("{take} of a stack of {} ({} for all)", a.count, coins(a.unit * a.count as f64))
                    } else if a.count > 1 {
                        format!("stack of {} for {}", a.count, coins(a.unit * a.count as f64))
                    } else {
                        format!("one for {}", coins(a.unit))
                    };
                    ui.label(RichText::new(what).color(p.muted));
                });
            }
            if l.picks.len() > 4 {
                ui.label(RichText::new(format!("   and {} more listings", l.picks.len() - 4)).color(p.muted));
            }
        }
        if c.recipe.id != HEART && c.lines.iter().any(|l| l.id == CHAMBER) {
            title(ui, "Turn chambers into hearts");
            ui.label("Every 9 Golemheart Chambers makes 1 Reassembled Golemheart.");
        }
        title(ui, "Take it to Golemsmith Gertrude");
        ui.label(format!("She's in the Golemforge at 9, 68, -293. Pick {}.", c.recipe.name));
        if c.recipe.disputed {
            ui.label(RichText::new("Guides disagree on this one: some say 1 Golemheart Chamber, others 1 Reassembled Golemheart. This uses the more expensive one, so check her menu.").color(p.warn));
        }
        title(ui, &format!("Sell on the {}", c.place()));
        match c.list_price {
            Some(v) if c.used_offer || !c.on_bazaar => {
                ui.horizontal(|ui| {
                    ui.label(if c.on_bazaar { "Sell offer at" } else { "Buy It Now at" });
                    copy_btn(ui, &format!("{v:.1}"), &format!("{v:.1}"));
                });
            }
            Some(v) => {
                ui.label(format!("Insta-sell at about {}", coins(v)));
            }
            None => {
                ui.label("No price right now.");
            }
        }
        if let (true, Some(cost)) = (c.on_bazaar, c.cost_each) {
            let show = |v: Option<f64>, none: &str| v.map_or(none.to_string(), |v| format!("{} each", plus(v - cost)));
            ui.label(RichText::new(format!("Sell offer: {}\nInsta-sell: {}", show(c.offer_net, "nothing to compare"), show(c.insta_net, "not enough buyers"))).color(p.muted));
        } else if !c.on_bazaar {
            ui.label(RichText::new("There's also a small fee for listing time.").color(p.muted));
        }
    }

    /// All crafts, even when "Bazaar sellers only" hides some.
    fn crafts_all(&self) -> Vec<Craft> {
        let Some(snap) = &self.snapshot else { return vec![] };
        let claim_mult = if self.s.f.use_mayor_tax { self.mayor.as_ref().map_or(1.0, |m| m.tax_mult) } else { 1.0 };
        let opts = ForgeOpts { bazaar_only: false, ..self.s.forge.clone() };
        Market { products: &snap.products, auctions: self.forge.auctions.as_ref(), tax: self.tax() / 100.0, claim_mult }.crafts(&opts)
    }
}

fn copy_btn(ui: &mut egui::Ui, label: &str, text: &str) {
    if theme::small_btn(ui, label).on_hover_text("Click to copy").clicked() {
        ui.ctx().copy_text(text.to_string());
    }
}

// ======================= Tests =======================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::BookEntry;

    fn product(id: &str, bid: f64, ask: Option<f64>, sold: u64, bought: u64) -> (String, Product) {
        let book = |p: f64, amount| BookEntry { amount, price: p, orders: 3 };
        let p = Product {
            id: id.into(),
            top_buy: Some(bid),
            top_sell: ask,
            buy_book: vec![book(bid, 8000), book(bid * 0.99, 9000)],
            sell_book: ask.map(|a| vec![book(a, 5000), book(a * 1.01, 9000)]).unwrap_or_default(),
            week_insta_sells: sold,
            week_insta_buys: bought,
            buy_order_count: 3,
            sell_offer_count: 3,
        };
        (id.into(), p)
    }

    fn products() -> HashMap<String, Product> {
        [
            product("COPPER_INGOT", 7.7, Some(15.0), 30_000_000, 30_000_000),
            product("ENCHANTED_IRON", 600.0, Some(650.0), 5_000_000, 5_000_000),
            product("SMALL_COPPER_ENGINE", 500_000.0, Some(900_000.0), 400, 300),
            product("LARGE_IRON_ENGINE", 210_000.0, None, 104, 1),
            product("GIANT_IRON_ENGINE", 2e6, Some(3e7), 50, 40),
        ]
        .into()
    }

    fn list(items: &[(f64, usize)]) -> Vec<Listing> {
        items.iter().enumerate().map(|(i, &(price, count))| Listing { unit: price / count as f64, count, uuid: format!("{price}-{i}") }).collect()
    }

    fn auctions() -> Auctions {
        let lists = [
            (HEART.to_string(), list(&[(300_000.0, 1), (41.0 * 390_000.0, 41)])),
            (CHAMBER.to_string(), list(&[(2_500.0, 5), (3_000.0, 6)])),
            ("LANTERN".to_string(), list(&[(4e6, 1), (4.2e6, 1), (5e6, 1)])),
        ];
        Auctions { unix: 0, lists: lists.into(), failed: 0 }
    }

    fn recipe(id: &str) -> &'static Recipe {
        RECIPES.iter().find(|r| r.id == id).unwrap()
    }

    fn near(a: Option<f64>, b: f64) {
        assert!(a.is_some_and(|a| (a - b).abs() < 0.01), "{a:?} should be {b}");
    }

    #[test]
    fn small_copper_engine_uses_the_cheapest_hearts() {
        let (p, a) = (products(), auctions());
        let m = Market { products: &p, auctions: Some(&a), tax: 0.0125, claim_mult: 1.0 };
        let c = m.craft(recipe("SMALL_COPPER_ENGINE"), &ForgeOpts::default());
        // 9 chambers at 500 each beat a second heart, plus one 300k heart and 256 ingots at 7.8.
        near(c.cost_each, 4_500.0 + 300_000.0 + 256.0 * 7.8);
        near(c.net, 899_999.9 * 0.9875);
        near(c.profit, 582_253.1);
        assert!(!c.risky());
    }

    #[test]
    fn missing_sell_offers_fall_back_to_insta_sell() {
        let (p, a) = (products(), auctions());
        let m = Market { products: &p, auctions: Some(&a), tax: 0.0125, claim_mult: 1.0 };
        let c = m.craft(recipe("LARGE_IRON_ENGINE"), &ForgeOpts::default());
        assert!(!c.used_offer);
        near(c.net, 210_000.0 * 0.9875);
        assert!(c.profit.unwrap() < 0.0);
        let g = m.craft(recipe("GIANT_IRON_ENGINE"), &ForgeOpts::default());
        assert!(g.flags.iter().any(|f| f.0 == "Offer price looks fake"));
    }

    #[test]
    fn auction_fees() {
        let p = HashMap::new();
        let m = Market { products: &p, auctions: None, tax: 0.0125, claim_mult: 1.0 };
        near(Some(m.auction_net(500_000.0)), 495_000.0);
        near(Some(m.auction_net(4_000_000.0)), 3_920_000.0);
        near(Some(m.auction_net(20_000_000.0)), 19_400_000.0);
        near(Some(m.auction_net(200_000_000.0)), 193_000_000.0);
        // Claim tax can't take the payout under 1M (the listing fee is separate).
        near(Some(m.auction_net(1_000_500.0)), 1_000_000.0 - 10_005.0);
    }

    #[test]
    fn needs_a_scan_and_enough_hearts() {
        let (p, a) = (products(), auctions());
        let m = Market { products: &p, auctions: None, tax: 0.0125, claim_mult: 1.0 };
        assert!(m.craft(recipe("SMALL_COPPER_ENGINE"), &ForgeOpts::default()).cost_each.is_none());
        let own = ForgeOpts { own_hearts: true, ..Default::default() };
        near(m.craft(recipe("SMALL_COPPER_ENGINE"), &own).cost_each, 256.0 * 7.8);
        let m = Market { products: &p, auctions: Some(&a), tax: 0.0125, claim_mult: 1.0 };
        let many = ForgeOpts { make: 50, ..Default::default() };
        assert!(m.craft(recipe("SMALL_COPPER_ENGINE"), &many).cost_each.is_none());
    }

    #[test]
    fn reads_stack_size_and_names() {
        use base64::Engine;
        use std::io::Write;
        let mut nbt = b"\x0a\x00\x00\x09\x00\x01i\x0a\x00\x00\x00\x01\x02\x00\x02id\x01\x53\x01\x00\x05Count".to_vec();
        nbt.extend([41, 0, 0]);
        let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
        gz.write_all(&nbt).unwrap();
        let b64 = base64::engine::general_purpose::STANDARD.encode(gz.finish().unwrap());
        assert_eq!(stack_size(&ItemBytes::Text(b64)), Some(41));
        assert_eq!(stack_size(&ItemBytes::Text("nope".into())), None);
        assert_eq!(auction_id("§aSmall Copper Engine", "UNCOMMON"), Some("SMALL_COPPER_ENGINE"));
        assert_eq!(auction_id("[Lvl 1] Copper Golem", "COMMON"), Some("PET_COPPER_GOLEM"));
        assert_eq!(auction_id("[Lvl 1] Copper Golem", "RARE"), None);
        assert_eq!(auction_id("Golem Sword", "RARE"), None);
    }

    #[test]
    fn auction_page_parses_and_skips_bids() {
        let page: ApiAuctions = {
            let json = r#"{"success":true,"totalPages":1,"auctions":[
                {"uuid":"a","item_name":"Golemheart Chamber","tier":"COMMON","starting_bid":500,"claimed":false,"end":9999999999999,"item_bytes":"x"},
                {"uuid":"b","item_name":"Golemheart Chamber","tier":"COMMON","starting_bid":500,"bin":true,"end":1,"item_bytes":{"type":0,"data":"x"}}]}"#;
            serde_json::from_str(json).unwrap()
        };
        let mut lists = HashMap::new();
        keep_listings(page, 1000, &mut HashSet::new(), &mut lists);
        assert!(lists.is_empty());
    }
}
