# Bazaar Flipper

A desktop app (written in Rust with [egui](https://github.com/emilk/egui)) that finds profitable
**Bazaar flips** in Hypixel SkyBlock using the public Hypixel API. No API key needed.

## Features

- **Order Flips** – best buy-order → sell-offer flips, sortable by coins/hour, profit, ROI, volume, competition.
- **Item details** – prices to place, profit calculator, estimated fill times, order book, live price chart.
- **NPC Flips** – items you can buy on the Bazaar for less than an NPC pays (respects the 500M/day NPC cap).
- **Watchlist** – star items to keep an eye on them.
- **Slot Planner** – splits your budget across the best low-risk flips to fill your order slots.
- **My Orders** – tracks your orders and alerts you (taskbar flash) when you're outbid or undercut,
  with a one-click "copy new price" button and a 7-day expiry countdown.
- **Auction Flips** – downloads every active auction, decodes each item (stars, recomb, pet level, skins,
  attributes, book enchants) and finds BINs listed below the next cheapest one. Profit is after the BIN listing
  fee (1% / 2% / 2.5%) and collection tax, with recent sale prices recorded while the app runs, risk warnings
  and one-click `/viewauction` copying.
- **Auto tax** – 1.25% base, −0.125% per Bazaar Flipper level, ×4 when Mayor Derpy is elected
  (current mayor is read from the Hypixel election API).
- **Risk warnings** – flags manipulated markets, low volume, heavy competition and the 0.1-coin anti-cheat cooldown.
- Settings, watchlist and orders are saved between launches.

## Download

Grab `Bazaar-Flipper.exe` from the [Releases](../../releases) page and double-click it (Windows).

## Build from source

```
cargo build --release
```

The app is at `target/release/bazaar-flipper(.exe)`.

## Data sources

- `https://api.hypixel.net/v2/skyblock/bazaar` – prices, order books, weekly volume
- `https://api.hypixel.net/v2/resources/skyblock/items` – item names and NPC sell prices
- `https://api.hypixel.net/v2/resources/skyblock/election` – current mayor (tax effects)
- `https://api.hypixel.net/v2/skyblock/auctions` and `.../auctions_ended` – active and recently sold auctions

Bazaar rules follow the Hypixel SkyBlock Wiki (Nov 2026). Profit numbers are estimates: other flippers
share the volume, so real results will be lower. Not affiliated with Hypixel.
