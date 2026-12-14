//! Auction House flips.
//!
//! Approach: download every active auction (about 47 pages), decode each BIN's item
//! data (gzipped NBT) to get its real SkyBlock ID and the things that change its price
//! (stars, recombobulator, pet level, attributes, book enchants...), group identical
//! items, and compare the cheapest BIN with the next one and with recent sales.
//!
//! Fees (Hypixel SkyBlock Wiki, Auction House page):
//! * BIN listing fee: 1% under 10M, 2% from 10M to 100M, 2.5% above 100M.
//! * Collection tax: 1% when claiming over 1M (never taking you below 1M). Mayor Derpy: 4x.
//! * New BINs can't be bought for 20 seconds. 14 active auctions (+3 per co-op member).

use super::*;
use base64::Engine;
use fastnbt::Value;
use std::io::Read;

const AH_URL: &str = "https://api.hypixel.net/v2/skyblock/auctions";
const AH_ENDED_URL: &str = "https://api.hypixel.net/v2/skyblock/auctions_ended";
const SALES_PER_ITEM: usize = 40;
const SALES_MAX_AGE_SECS: u64 = 7 * 24 * 3600;

// ======================= API types =======================

#[derive(Deserialize)]
struct ApiAhPage {
    #[serde(default)]
    success: bool,
    #[serde(rename = "totalPages", default)]
    total_pages: u32,
    #[serde(rename = "lastUpdated", default)]
    last_updated: u64,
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
    category: String,
    #[serde(default)]
    starting_bid: f64,
    #[serde(default)]
    bin: bool,
    #[serde(default)]
    item_bytes: String,
    #[serde(default)]
    item_lore: String,
}

#[derive(Deserialize)]
struct ApiEnded {
    #[serde(default)]
    success: bool,
    #[serde(default)]
    auctions: Vec<ApiEndedAuction>,
}

#[derive(Deserialize)]
struct ApiEndedAuction {
    auction_id: String,
    #[serde(default)]
    price: f64,
    #[serde(default)]
    item_bytes: String,
    #[serde(default)]
    timestamp: u64,
}

// ======================= Data =======================

/// What makes two items "the same" for pricing.
#[derive(Clone)]
pub struct AhItem {
    pub key: String,
    pub base_id: String,
    pub tier: String,
    /// Display title for items whose name isn't just the base item (pets, books, runes).
    pub title: Option<String>,
    /// Price-relevant tags that are part of the key (stars, recomb, attributes...).
    pub tags: Vec<String>,
    /// Enchantments (shown, but not part of the key).
    pub enchants: Vec<String>,
    /// Extra info (shown, not part of the key), e.g. pet held item.
    pub extras: Vec<String>,
}

#[derive(Clone)]
pub struct Listing {
    pub uuid: String,
    pub price: f64,
    pub item_name: String,
    pub lore: String,
    pub category: String,
    pub item: AhItem,
}

pub struct AhSnapshot {
    pub last_updated: u64,
    pub total: usize,
    pub bins: usize,
    pub failed_pages: u32,
    pub seconds: f64,
    /// key -> BIN listings, cheapest first.
    pub groups: HashMap<String, Vec<Listing>>,
}

pub struct Sale {
    pub auction_id: String,
    pub key: String,
    pub price: f64,
    pub ts: u64,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
pub struct AhFilters {
    pub search: String,
    pub category: String,
    pub min_profit: f64,
    pub min_roi: f64,
    pub max_price: f64,
    pub min_listings: u32,
    pub only_with_sales: bool,
    pub hide_risky: bool,
    pub auto_refresh: bool,
}

impl Default for AhFilters {
    fn default() -> Self {
        Self {
            search: String::new(),
            category: "All".into(),
            min_profit: 500_000.0,
            min_roi: 5.0,
            max_price: 0.0,
            min_listings: 3,
            only_with_sales: false,
            hide_risky: false,
            auto_refresh: true,
        }
    }
}

const CATEGORIES: [&str; 7] = ["All", "weapon", "armor", "accessories", "consumables", "blocks", "misc"];

// ======================= NBT decoding =======================

fn nbt_root(b64: &str) -> Option<Value> {
    let gz = base64::engine::general_purpose::STANDARD.decode(b64.trim()).ok()?;
    let mut raw = Vec::new();
    flate2::read::GzDecoder::new(&gz[..]).read_to_end(&mut raw).ok()?;
    fastnbt::from_bytes(&raw).ok()
}

fn get<'a>(v: &'a Value, k: &str) -> Option<&'a Value> {
    match v {
        Value::Compound(m) => m.get(k),
        _ => None,
    }
}

fn as_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Byte(x) => Some(*x as i64),
        Value::Short(x) => Some(*x as i64),
        Value::Int(x) => Some(*x as i64),
        Value::Long(x) => Some(*x),
        _ => None,
    }
}

fn as_str(v: &Value) -> Option<&str> {
    match v {
        Value::String(s) => Some(s),
        _ => None,
    }
}

/// A compound of name -> number, sorted by name.
fn int_map(v: Option<&Value>) -> Vec<(String, i64)> {
    let mut out: Vec<(String, i64)> = match v {
        Some(Value::Compound(m)) => m.iter().filter_map(|(k, v)| Some((k.clone(), as_i64(v)?))).collect(),
        _ => vec![],
    };
    out.sort();
    out
}

fn roman(n: i64) -> String {
    const R: [&str; 11] = ["0", "I", "II", "III", "IV", "V", "VI", "VII", "VIII", "IX", "X"];
    R.get(n as usize).map(|s| s.to_string()).unwrap_or_else(|| n.to_string())
}

fn ench_name(id: &str, lvl: i64) -> String {
    format!("{} {}", pretty_id(id), roman(lvl))
}

/// Decode an auction's item bytes into a pricing key.
pub fn decode_item(b64: &str, fallback_tier: &str) -> Option<AhItem> {
    let root = nbt_root(b64)?;
    let first = match get(&root, "i")? {
        Value::List(l) => l.first()?,
        _ => return None,
    };
    let tag = get(first, "tag")?;
    let ea = get(tag, "ExtraAttributes")?;
    let mut id = as_str(get(ea, "id")?)?.to_string();
    let name = get(tag, "display")
        .and_then(|d| get(d, "Name"))
        .and_then(as_str)
        .map(strip_codes)
        .unwrap_or_default();

    // Rarity: newer items carry it as the tooltip style; fall back to the auction's tier.
    let mut tier = get(first, "components")
        .and_then(|c| get(c, "minecraft:tooltip_style"))
        .and_then(as_str)
        .and_then(|s| s.rsplit(':').next())
        .map(|s| s.to_uppercase())
        .unwrap_or_else(|| fallback_tier.to_uppercase());

    let mut key_parts: Vec<String> = Vec::new();
    let mut tags: Vec<String> = Vec::new();
    let mut extras: Vec<String> = Vec::new();
    let mut title = None;

    if id == "PET" {
        let info = get(ea, "petInfo")
            .and_then(as_str)
            .and_then(|s| serde_json::from_str::<serde_json::Value>(s).ok());
        if let Some(info) = info {
            if let Some(t) = info["type"].as_str() {
                id = format!("PET_{t}");
            }
            if let Some(t) = info["tier"].as_str() {
                tier = t.to_uppercase();
            }
            if let Some(h) = info["heldItem"].as_str() {
                extras.push(format!("Holding {}", pretty_id(h)));
            }
            if let Some(s) = info["skin"].as_str() {
                key_parts.push(format!("skin:{s}"));
                tags.push(format!("{} skin", pretty_id(s)));
            }
        }
        let lvl: i64 = name
            .strip_prefix("[Lvl ")
            .and_then(|r| r.split(']').next())
            .and_then(|n| n.trim().parse().ok())
            .unwrap_or(1);
        let bucket = if lvl >= 100 {
            lvl.to_string()
        } else {
            let lo = (lvl / 10) * 10;
            format!("{}-{}", lo.max(1), lo + 9)
        };
        key_parts.push(format!("lvl{bucket}"));
        let pet_name = name.split("] ").nth(1).unwrap_or(&name).to_string();
        title = Some(format!("{pet_name} (Lvl {bucket})"));
    }

    let stars = get(ea, "upgrade_level")
        .or_else(|| get(ea, "dungeon_item_level"))
        .and_then(as_i64)
        .unwrap_or(0);
    if stars > 0 {
        key_parts.push(format!("stars{stars}"));
        tags.push(format!("{stars}★"));
    }
    if get(ea, "rarity_upgrades").and_then(as_i64).unwrap_or(0) > 0 {
        key_parts.push("recomb".into());
        tags.push("Recomb".into());
    }
    for (a, lvl) in int_map(get(ea, "attributes")) {
        key_parts.push(format!("attr:{a}{lvl}"));
        tags.push(format!("{} {lvl}", pretty_id(&a)));
    }

    let enchants_raw = int_map(get(ea, "enchantments"));
    let enchants: Vec<String> = enchants_raw.iter().map(|(e, l)| ench_name(e, *l)).collect();

    match id.as_str() {
        "ENCHANTED_BOOK" => {
            for (e, l) in &enchants_raw {
                key_parts.push(format!("ench:{e}{l}"));
            }
            if !enchants.is_empty() {
                title = Some(format!("Book: {}", enchants.join(", ")));
            }
        }
        "RUNE" | "UNIQUE_RUNE" => {
            let runes = int_map(get(ea, "runes"));
            for (r, l) in &runes {
                key_parts.push(format!("rune:{r}{l}"));
            }
            if let Some((r, l)) = runes.first() {
                title = Some(format!("{} Rune {}", pretty_id(r), roman(*l)));
            }
        }
        _ => {}
    }

    let key = format!("{id}|{tier}|{}", key_parts.join("|"));
    Some(AhItem { key, base_id: id, tier, title, tags, enchants, extras })
}

// ======================= Fetching =======================

fn convert(auctions: Vec<ApiAuction>, total: &mut usize, bins: &mut usize) -> Vec<Listing> {
    *total += auctions.len();
    auctions
        .into_iter()
        .filter(|a| a.bin)
        .filter_map(|a| {
            let item = decode_item(&a.item_bytes, &a.tier)?;
            Some(Listing {
                uuid: a.uuid,
                price: a.starting_bid,
                item_name: clean_stars(&strip_codes(&a.item_name)),
                lore: a.item_lore,
                category: a.category,
                item,
            })
        })
        .inspect(|_| *bins += 1)
        .collect()
}

pub fn fetch_auctions() -> Result<AhSnapshot, String> {
    let started = Instant::now();
    let first: ApiAhPage = get_json(&format!("{AH_URL}?page=0"))?;
    if !first.success {
        return Err("auction API returned success=false".into());
    }
    let pages = first.total_pages.max(1);
    let last_updated = first.last_updated;
    let (mut total, mut bins) = (0usize, 0usize);
    let mut listings = convert(first.auctions, &mut total, &mut bins);
    let mut failed_pages = 0;

    // Download the other pages 12 at a time; decoding happens in the same threads.
    let page_nums: Vec<u32> = (1..pages).collect();
    for chunk in page_nums.chunks(12) {
        let results: Vec<Result<(Vec<Listing>, usize, usize), String>> = std::thread::scope(|s| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|&p| {
                    s.spawn(move || {
                        let page: ApiAhPage = get_json(&format!("{AH_URL}?page={p}"))?;
                        let (mut t, mut b) = (0, 0);
                        let l = convert(page.auctions, &mut t, &mut b);
                        Ok((l, t, b))
                    })
                })
                .collect();
            handles.into_iter().map(|h| h.join().unwrap_or(Err("thread panicked".into()))).collect()
        });
        for r in results {
            match r {
                Ok((l, t, b)) => {
                    listings.extend(l);
                    total += t;
                    bins += b;
                }
                Err(_) => failed_pages += 1,
            }
        }
    }

    let mut groups: HashMap<String, Vec<Listing>> = HashMap::new();
    for l in listings {
        groups.entry(l.item.key.clone()).or_default().push(l);
    }
    for list in groups.values_mut() {
        list.sort_by(|a, b| a.price.total_cmp(&b.price));
        // Only the cheapest few are ever shown in detail: free the rest's lore.
        for l in list.iter_mut().skip(8) {
            l.lore = String::new();
        }
    }
    Ok(AhSnapshot {
        last_updated,
        total,
        bins,
        failed_pages,
        seconds: started.elapsed().as_secs_f64(),
        groups,
    })
}

pub fn fetch_ended() -> Result<Vec<Sale>, String> {
    let r: ApiEnded = get_json(AH_ENDED_URL)?;
    if !r.success {
        return Err("ended-auctions API returned success=false".into());
    }
    Ok(r.auctions
        .into_iter()
        .filter_map(|a| {
            let item = decode_item(&a.item_bytes, "")?;
            Some(Sale { auction_id: a.auction_id, key: item.key, price: a.price, ts: a.timestamp / 1000 })
        })
        .collect())
}

/// Listing fee + collection tax for selling a BIN at `sell`.
pub fn ah_fees(sell: f64, derpy: bool) -> (f64, f64) {
    let rate = if sell > 100e6 {
        0.025
    } else if sell >= 10e6 {
        0.02
    } else {
        0.01
    };
    let listing = sell * rate;
    let collect = if sell > 1e6 {
        (sell * 0.01 * if derpy { 4.0 } else { 1.0 }).min(sell - 1e6)
    } else {
        0.0
    };
    (listing, collect)
}

fn median(v: &[f64]) -> Option<f64> {
    if v.is_empty() {
        return None;
    }
    let mut s = v.to_vec();
    s.sort_by(|a, b| a.total_cmp(b));
    let m = s.len() / 2;
    Some(if s.len() % 2 == 0 { (s[m - 1] + s[m]) / 2.0 } else { s[m] })
}

fn ago(ts: u64) -> String {
    let secs = now_unix().saturating_sub(ts);
    if secs < 3600 {
        format!("{} min ago", secs / 60)
    } else if secs < 48 * 3600 {
        format!("{} h ago", secs / 3600)
    } else {
        format!("{} days ago", secs / 86400)
    }
}

/// One computed AH flip.
pub struct AhFlip {
    pub buy: f64,
    pub next: f64,
    pub sell: f64,
    pub listing_fee: f64,
    pub collect_tax: f64,
    pub profit: f64,
    pub roi: f64,
    pub sales: usize,
    pub median_sale: Option<f64>,
    pub risks: Vec<&'static str>,
}

// ======================= App integration =======================

impl App {
    pub(crate) fn derpy(&self) -> bool {
        self.mayor.as_ref().is_some_and(|m| m.tax_mult > 1.0)
    }

    pub(crate) fn ah_title(&self, item: &AhItem) -> String {
        let base = item.title.clone().unwrap_or_else(|| self.name(&item.base_id));
        if item.tags.is_empty() {
            base
        } else {
            format!("{base} [{}]", item.tags.join(", "))
        }
    }

    pub(crate) fn ah_flip(&self, list: &[Listing]) -> Option<AhFlip> {
        if list.len() < 2 {
            return None;
        }
        let key = &list[0].item.key;
        let buy = list[0].price;
        let next = list[1].price;
        let prices: Vec<f64> = self.s.sales.get(key).map(|v| v.iter().map(|s| s.1).collect()).unwrap_or_default();
        let median_sale = median(&prices);
        let mut sell = next - 1.0;
        // With enough sales, don't expect more than items actually sell for.
        if let (Some(m), true) = (median_sale, prices.len() >= 3) {
            sell = sell.min(m);
        }
        let (listing_fee, collect_tax) = ah_fees(sell, self.derpy());
        let profit = sell - listing_fee - collect_tax - buy;
        let mut risks = Vec::new();
        if list.len() < 3 {
            risks.push("Only 2 listed: the price isn't well established");
        }
        if prices.is_empty() {
            risks.push("No sales seen yet: the app learns sale prices while it runs");
        }
        if buy < next * 0.5 {
            risks.push("Far cheaper than the rest: check its enchants, reforge and gems in game before buying");
        }
        if list.len() >= 3 && list[2].price > next * 1.5 {
            risks.push("Only one other cheap listing: if it sells first your sell price is higher, if not you compete with it");
        }
        Some(AhFlip {
            buy,
            next,
            sell,
            listing_fee,
            collect_tax,
            profit,
            roi: profit / buy * 100.0,
            sales: prices.len(),
            median_sale,
            risks,
        })
    }

    pub(crate) fn auction_rows(&self) -> Vec<Row> {
        let Some(ah) = &self.ah else { return vec![] };
        let f = &self.s.ah;
        let q = f.search.trim().to_lowercase();
        let mut rows = Vec::new();
        for (key, list) in &ah.groups {
            let first = &list[0];
            if f.category != "All" && first.category != f.category {
                continue;
            }
            if (list.len() as u32) < f.min_listings.max(2) {
                continue;
            }
            if f.max_price > 0.0 && first.price > f.max_price {
                continue;
            }
            let Some(fl) = self.ah_flip(list) else { continue };
            if fl.profit < f.min_profit || fl.roi < f.min_roi {
                continue;
            }
            if f.only_with_sales && fl.sales == 0 {
                continue;
            }
            if f.hide_risky && !fl.risks.is_empty() {
                continue;
            }
            let title = self.ah_title(&first.item);
            if !q.is_empty() && !title.to_lowercase().contains(&q) && !first.item_name.to_lowercase().contains(&q) {
                continue;
            }
            let risk = if fl.risks.is_empty() { String::new() } else { format!("⚠ {}", fl.risks.len()) };
            let tier = first.item.tier.clone();
            rows.push(Row {
                id: key.clone(),
                cells: vec![
                    (title.clone(), Some(rarity_color(&tier))),
                    (pretty_id(&tier), Some(rarity_color(&tier))),
                    (coins(fl.buy), Some(BLUE)),
                    (coins(fl.next), None),
                    (coins(fl.sell), None),
                    (coins(fl.profit), Some(margin_color(fl.profit))),
                    (format!("{:.1}%", fl.roi), Some(margin_color(fl.roi))),
                    (list.len().to_string(), None),
                    (fl.sales.to_string(), None),
                    (fl.median_sale.map_or("-".into(), coins), None),
                    (risk, Some(ORANGE)),
                ],
                keys: vec![
                    Key::S(title),
                    Key::S(tier),
                    Key::N(fl.buy),
                    Key::N(fl.next),
                    Key::N(fl.sell),
                    Key::N(fl.profit),
                    Key::N(fl.roi),
                    Key::N(list.len() as f64),
                    Key::N(fl.sales as f64),
                    Key::N(fl.median_sale.unwrap_or(0.0)),
                    Key::N(fl.risks.len() as f64),
                ],
                tooltip: (!fl.risks.is_empty()).then(|| fl.risks.join("\n")),
            });
        }
        rows
    }

    pub(crate) fn refresh_auctions(&mut self, ctx: &egui::Context) {
        if self.ah_loading {
            return;
        }
        self.ah_loading = true;
        self.ah_last = Some(Instant::now());
        self.spawn(ctx, || Msg::Auctions(fetch_auctions()));
    }

    pub(crate) fn refresh_ended(&mut self, ctx: &egui::Context) {
        self.ended_last = Some(Instant::now());
        self.spawn(ctx, || Msg::Ended(fetch_ended()));
    }

    pub(crate) fn record_sales(&mut self, sales: Vec<Sale>) {
        if self.seen_ended.len() > 20_000 {
            self.seen_ended.clear();
        }
        let cutoff = now_unix().saturating_sub(SALES_MAX_AGE_SECS);
        for s in sales {
            if !self.seen_ended.insert(s.auction_id) {
                continue;
            }
            let v = self.s.sales.entry(s.key).or_default();
            if v.iter().any(|(t, p)| *t == s.ts && *p == s.price) {
                continue; // already saved from a previous run
            }
            v.push((s.ts, s.price));
            v.retain(|(t, _)| *t >= cutoff);
            if v.len() > SALES_PER_ITEM {
                let drop = v.len() - SALES_PER_ITEM;
                v.drain(..drop);
            }
        }
        self.s.sales.retain(|_, v| !v.is_empty() && v.iter().any(|(t, _)| *t >= cutoff));
    }

    pub(crate) fn auction_filters_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("ah_filters").resizable(true).default_width(250.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                ui.heading("Auction filters");
                ui.add(egui::TextEdit::singleline(&mut self.s.ah.search).hint_text("Search items..."));
                egui::ComboBox::from_label("Category")
                    .selected_text(pretty_id(&self.s.ah.category))
                    .show_ui(ui, |ui| {
                        for c in CATEGORIES {
                            ui.selectable_value(&mut self.s.ah.category, c.to_string(), pretty_id(c));
                        }
                    });
                ui.checkbox(&mut self.s.ah.hide_risky, "Hide risky flips (⚠)");
                ui.checkbox(&mut self.s.ah.only_with_sales, "Only items with sales seen");
                ui.separator();
                egui::Grid::new("ah_num").num_columns(2).spacing([8.0, 6.0]).show(ui, |ui| {
                    ui.label("Min profit");
                    coin_input(ui, &mut self.s.ah.min_profit, 50_000.0);
                    ui.end_row();
                    ui.label("Min ROI %");
                    ui.add(egui::DragValue::new(&mut self.s.ah.min_roi).speed(0.5).range(0.0..=10_000.0).suffix("%"));
                    ui.end_row();
                    ui.label("Max price").on_hover_text("Most you want to spend on one item. 0 = no limit");
                    coin_input(ui, &mut self.s.ah.max_price, 100_000.0);
                    ui.end_row();
                    ui.label("Min listed").on_hover_text("More listings = more reliable price");
                    ui.add(egui::DragValue::new(&mut self.s.ah.min_listings).range(2..=100));
                    ui.end_row();
                });
                ui.horizontal_wrapped(|ui| {
                    ui.label("Max price:");
                    for (label, v) in [("Any", 0.0), ("1M", 1e6), ("10M", 1e7), ("100M", 1e8), ("1B", 1e9)] {
                        if ui.small_button(label).clicked() {
                            self.s.ah.max_price = v;
                        }
                    }
                });
                ui.add_space(4.0);
                if ui.button("Reset filters").clicked() {
                    let auto = self.s.ah.auto_refresh;
                    self.s.ah = AhFilters { auto_refresh: auto, ..AhFilters::default() };
                }
                ui.separator();
                ui.label(RichText::new("Auction data").strong());
                ui.horizontal(|ui| {
                    if ui.add_enabled(!self.ah_loading, egui::Button::new("⟳ Refresh auctions")).clicked() {
                        self.refresh_auctions(ctx);
                    }
                    if self.ah_loading {
                        ui.spinner();
                    }
                });
                ui.checkbox(&mut self.s.ah.auto_refresh, "Auto-refresh every 60 s");
                if let Some(ah) = &self.ah {
                    let age = (now_unix() * 1000).saturating_sub(ah.last_updated) / 1000;
                    ui.label(format!("{} auctions, {} BIN", ah.total, ah.bins));
                    ui.label(format!("Loaded in {:.1}s, data {age}s old", ah.seconds));
                    if ah.failed_pages > 0 {
                        ui.label(RichText::new(format!("{} pages failed to load", ah.failed_pages)).color(ORANGE));
                    }
                }
                if let Some(e) = &self.ah_error {
                    ui.label(RichText::new(format!("Error: {e}")).color(RED));
                }
                let tracked: usize = self.s.sales.values().map(|v| v.len()).sum();
                ui.label(RichText::new(format!("Sales remembered: {tracked}")).weak())
                    .on_hover_text("The app saves recent sale prices (last 7 days) while it's open, to judge what items really sell for.");
                ui.separator();
                ui.label(RichText::new(
                    "Tip: Hypixel's data is up to 1 minute old and new BINs can't be bought for 20s, \
                     so flipping bots often get the very best deals first. Flips with a few listings \
                     and steady sales are the most reliable.",
                ).weak().small());
            });
        });
    }

    pub(crate) fn auction_detail_panel(&mut self, ctx: &egui::Context) {
        let Some(key) = self.ah_selected.clone() else { return };
        let Some(list) = self.ah.as_ref().and_then(|a| a.groups.get(&key)).cloned() else { return };
        let first = &list[0];
        let title = self.ah_title(&first.item);
        let fl = self.ah_flip(&list);
        let mut sales = self.s.sales.get(&key).cloned().unwrap_or_default();
        sales.sort_by(|a, b| b.0.cmp(&a.0));

        egui::SidePanel::right("ah_detail").resizable(true).default_width(390.0).show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.heading(RichText::new(&title).strong().color(rarity_color(&first.item.tier)));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui.button("✖").on_hover_text("Close").clicked() {
                            self.ah_selected = None;
                        }
                    });
                });
                ui.label(RichText::new(format!("{}  -  {}", pretty_id(&first.item.tier), first.item.base_id)).weak().small());
                ui.horizontal(|ui| {
                    if ui.button("Copy /viewauction (cheapest)").on_hover_text("Paste in Minecraft chat to open the auction").clicked() {
                        ui.ctx().copy_text(format!("/viewauction {}", first.uuid));
                    }
                });
                ui.separator();

                if let Some(fl) = &fl {
                    egui::Grid::new("ah_calc").num_columns(2).spacing([16.0, 4.0]).show(ui, |ui| {
                        let line = |ui: &mut egui::Ui, k: &str, v: String, c: Option<Color32>| {
                            ui.label(k);
                            let mut t = RichText::new(v).strong();
                            if let Some(c) = c {
                                t = t.color(c);
                            }
                            ui.label(t);
                            ui.end_row();
                        };
                        line(ui, "Buy cheapest BIN", coins(fl.buy), Some(BLUE));
                        line(ui, "Next cheapest BIN", coins(fl.next), None);
                        if let Some(m) = fl.median_sale {
                            line(ui, &format!("Median of {} sales", fl.sales), coins(m), None);
                        }
                        line(ui, "List it at", coins(fl.sell), Some(BLUE));
                        line(ui, "Listing fee", format!("-{}", coins(fl.listing_fee)), Some(RED));
                        line(ui, if self.derpy() { "Collection tax (Derpy 4x)" } else { "Collection tax" }, format!("-{}", coins(fl.collect_tax)), Some(RED));
                        line(ui, "Profit", coins(fl.profit), Some(margin_color(fl.profit)));
                        line(ui, "ROI", format!("{:.1}%", fl.roi), Some(margin_color(fl.roi)));
                    });
                    for r in &fl.risks {
                        ui.label(RichText::new(format!("⚠ {r}")).color(ORANGE));
                    }
                }
                ui.separator();

                ui.label(RichText::new(format!("Cheapest BINs ({} listed)", list.len())).strong());
                let mut copy = None;
                egui::Grid::new("ah_list").striped(true).num_columns(3).spacing([10.0, 4.0]).show(ui, |ui| {
                    for l in list.iter().take(8) {
                        ui.label(RichText::new(coins(l.price)).strong());
                        ui.label(RichText::new(&l.item_name).small());
                        if ui.small_button("Copy").on_hover_text("Copy /viewauction for this listing").clicked() {
                            copy = Some(l.uuid.clone());
                        }
                        ui.end_row();
                    }
                });
                if let Some(u) = copy {
                    ctx.copy_text(format!("/viewauction {u}"));
                }
                ui.separator();

                ui.label(RichText::new("Recent sales").strong());
                if sales.is_empty() {
                    ui.label(RichText::new("None seen yet. Leave the app open: it records every sale Hypixel reports.").weak());
                } else {
                    let prices: Vec<f64> = sales.iter().map(|s| s.1).collect();
                    let lo = prices.iter().cloned().fold(f64::MAX, f64::min);
                    let hi = prices.iter().cloned().fold(f64::MIN, f64::max);
                    ui.label(format!("{} sales  -  low {}  -  high {}", sales.len(), coins(lo), coins(hi)));
                    egui::Grid::new("ah_sales").num_columns(2).spacing([16.0, 2.0]).show(ui, |ui| {
                        for (ts, p) in sales.iter().take(10) {
                            ui.label(coins(*p));
                            ui.label(RichText::new(ago(*ts)).weak());
                            ui.end_row();
                        }
                    });
                }
                ui.separator();

                if !first.item.enchants.is_empty() || !first.item.extras.is_empty() {
                    ui.label(RichText::new("Cheapest item has").strong());
                    for e in first.item.extras.iter().chain(first.item.enchants.iter()) {
                        ui.label(RichText::new(e).small());
                    }
                    ui.separator();
                }
                egui::CollapsingHeader::new("Item description (cheapest)").default_open(false).show(ui, |ui| {
                    ui.label(RichText::new(strip_codes(&first.lore)).small());
                });
            });
        });
    }

    pub(crate) fn auction_tab(&mut self, ui: &mut egui::Ui) {
        if self.ah.is_none() {
            ui.centered_and_justified(|ui| {
                if let Some(e) = &self.ah_error {
                    ui.label(format!("Couldn't load auctions: {e}"));
                } else {
                    ui.label("Downloading all auctions (about 47 pages, takes a few seconds)...");
                }
            });
            return;
        }
        ui.label(RichText::new(format!(
            "Profit is after the BIN listing fee and collection tax{}. Items are matched by ID, rarity, stars, recomb, pet level and attributes; enchants and reforges are not compared.",
            if self.derpy() { " (Derpy: 4x collection tax)" } else { "" }
        )).weak());
        let rows = self.auction_rows();
        self.draw_table(ui, 0, &[
            "Item", "Rarity", "Lowest BIN", "Next BIN", "Sell at", "Profit", "ROI",
            "Listed", "Sales seen", "Median sale", "Risk",
        ], rows, true);
    }
}

pub fn rarity_color(tier: &str) -> Color32 {
    match tier {
        "COMMON" => Color32::from_rgb(220, 220, 220),
        "UNCOMMON" => Color32::from_rgb(85, 255, 85),
        "RARE" => Color32::from_rgb(85, 140, 255),
        "EPIC" => Color32::from_rgb(190, 90, 255),
        "LEGENDARY" => Color32::from_rgb(255, 170, 0),
        "MYTHIC" => Color32::from_rgb(255, 100, 255),
        "DIVINE" => Color32::from_rgb(85, 255, 255),
        "SPECIAL" | "VERY_SPECIAL" => Color32::from_rgb(255, 85, 85),
        _ => Color32::GRAY,
    }
}

/// Hypixel's star symbols aren't in the app's font: ✪ -> ★, master stars ➊..➎ -> +1..+5.
fn clean_stars(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        match c {
            '✪' => out.push('★'),
            '➊'..='➎' => out.push_str(&format!(" +{}", c as u32 - '➊' as u32 + 1)),
            _ => out.push(c),
        }
    }
    out
}
