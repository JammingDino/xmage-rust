# Arena-style hand: research notes and spec

These notes describe how MTG Arena's hand behaves on desktop, and what the GPUI client's opt-in **Arena fan** hand style should copy, plus what it should do better. The default stays the flat row.

## How Arena's hand behaves (desktop)

**Position.** The hand sits at the bottom centre. Cards are partly off-screen: only the top portion of each card (name, cost and upper art) shows until you hover. The opponent's hand is a row of card backs at the top of the screen.

**Fan and overlap.**
- Cards overlap like a held hand, on a gentle arc. Outer cards are rotated a few degrees outward and sit slightly lower.
- The more cards you hold, the more they overlap and the smaller they get.
- With large hands only a thin left-edge sliver of each card stays visible, which players complain is hard to read. Source: r/MagicArena, "Can we get better UI when dealing with a large number of cards".

**Hover.**
- The hovered card rises, straightens to 0° and grows, so it is fully readable above the board.
- Its neighbours slide apart a little so it stands clear.
- A common complaint is that Arena uses the enlarged card's hitbox for hover. Once a card lifts, it keeps the hover even when the pointer moves onto the visible strip of a neighbour, which makes scanning a hand feel sticky. Source: r/MagicArena, "Why the hand UI feels so bad: it uses the expanded hitbox for hover".

**Playable highlight.** Cards you can cast or play right now get a coloured glow around the frame (blue in Arena). Unplayable cards have no glow. The highlight updates whenever priority or available mana changes.

**Casting.**
- The usual way is to drag a card up out of the hand and drop it over the battlefield. Dropping it back into the hand cancels.
- Double-clicking a card also plays it. Source: r/MagicArena, "Unable to drag cards from hand… only way… double-clicking"; Steam discussion "you can play a card by double-clicking it".
- X spells: drag to cast, choose X, then pay. Source: r/MagicArena, "How do I cast X spells".
- After the drop, any targeting or payment steps follow as normal prompts.

**Card count.** There's no persistent number. The fan itself shows the count, and the opponent's backs show theirs.

**Other.**
- Hovering a card for a while shows keyword reminders. Draftsim, "All 15 Settings in MTG Arena Explained".
- The hand stays visible during targeting. Cards that are legal choices (for example, a discard) light up in the same way.

## What our Arena fan does

| Aspect | Behaviour |
|---|---|
| Layout | Cards centred at the bottom on an arc. Rotation `k * min(4°, 28°/n)`, where `k` is the offset from the centre index. Vertical drop `|k| * 5px`. Card width ≈ 120 px at 1×. |
| Overlap | Step between cards `min(card_w * 0.85, (avail_w - card_w) / (n - 1))`, so a small hand doesn't overlap and a big one compresses. Never narrower than 28 px of visible card. |
| Off-screen | Each card sinks so roughly 60% of it shows at rest. |
| Hover | Lift by about 40% of the card height, scale ×1.35, rotation 0, drawn above everything. Neighbours shift ±12 px. |
| Hover hit-testing | **Better than Arena.** A card owns only its visible slice (from its left edge to the next card's left edge) while it isn't lifted, so moving the pointer along the hand moves the hover card by card. The lifted rectangle never steals hover. |
| Playable glow | Green outer glow (`theme::good()`) when `GameState::is_playable(card.id)`. Cards the open prompt accepts (`clickable()`) glow with the accent colour instead. |
| Play | **Click plays**, the same as the flat hand: `send_uuid(card.id)`. **Drag up**: once the pointer has moved more than 60 px upward from the press point, the card follows the pointer at its lifted size. Releasing above the hand area sends the same `send_uuid`, and releasing inside the hand cancels. Nothing a click couldn't do. |
| Count | A small "n cards" badge to the right of the fan. The library, graveyard and exile piles sit next to the avatar (see table layouts). |
| Animation | Optional: a short ease (~120 ms) on lift and drop if GPUI's animation API makes it easy, otherwise instant. |
| Watcher | The hand is read-only: no glow, no drag. Show the watched perspective's hand if the GameView carries it, otherwise card backs. |

## Not copied
- Arena's half-hidden cards with many cards in hand. We always keep the name strip readable (28 px minimum).
- Auto-tapping and mana auto-payment. That remains the server's job, driven by the existing Game settings.
