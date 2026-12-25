# Coinforge

A desktop app (written in Rust with [egui](https://github.com/emilk/egui)) that finds profitable
**Bazaar flips** and **Golemforge crafts** in Hypixel SkyBlock using the public Hypixel API. No API key needed.
(It used to be called Bazaar Flipper. Your saved settings, watchlist and orders carry over.)

## Features

- **Order Flips** – best buy-order → sell-offer flips, sortable by coins/hour, profit, ROI, volume, competition.
- **Item details** – prices to place, profit calculator, estimated fill times, order book, live price chart.
- **NPC Flips** – items you can buy on the Bazaar for less than an NPC pays (respects the 500M/day NPC cap).
- **Golemforge** – what each of Golemsmith Gertrude's crafts costs, sells for and earns after tax, with a shopping list.
  Ingots and engines use Bazaar prices; Golemhearts and other Auction House items come from scanning its Buy It Now listings.
- **Three looks** – Retro, Apple and Mixed, each in light and dark, with see-through panels over a drawn scene.
- **Watchlist** – star items to keep an eye on them.
- **Slot Planner** – splits your budget across the best low-risk flips to fill your order slots.
- **My Orders** – tracks your orders and alerts you (taskbar flash) when you're outbid or undercut,
  with a one-click "copy new price" button and a 7-day expiry countdown.
- **Auto tax** – 1.25% base, −0.125% per Bazaar Flipper level, ×4 when Mayor Derpy is elected
  (current mayor is read from the Hypixel election API).
- **Risk warnings** – flags manipulated markets, low volume, heavy competition and the 0.1-coin anti-cheat cooldown.
- Settings, watchlist and orders are saved between launches.

## Download

Grab `Coinforge.exe` from the [Releases](../../releases) page and double-click it (Windows).

## Build from source

```
cargo build --release
```

The app is at `target/release/coinforge(.exe)`.

## Data sources

- `https://api.hypixel.net/v2/skyblock/bazaar` – prices, order books, weekly volume
- `https://api.hypixel.net/v2/resources/skyblock/items` – item names and NPC sell prices
- `https://api.hypixel.net/v2/skyblock/auctions` – Golemheart and craft prices (only when you scan)
- `https://api.hypixel.net/v2/resources/skyblock/election` – current mayor (tax effects)

Bazaar rules follow the Hypixel SkyBlock Wiki (Nov 2026). Golemforge recipes are from SkyBlock 0.28 (Dec 2026) and are
stored in `src/forge.rs`, so they need updating by hand if Hypixel changes them. Profit numbers are estimates: other flippers
share the volume, so real results will be lower. Not affiliated with Hypixel.

Fonts: [Inter](https://github.com/rsms/inter) and [DotGothic16](https://github.com/fontworks-fonts/DotGothic16), both under the SIL Open Font License (see `assets/fonts`).
