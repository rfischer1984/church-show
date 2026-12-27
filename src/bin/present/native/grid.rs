//! Where the cards of the slide grid go: each service item is a panel with a header row and its cards
//! from a new row under it, sections (blocks) stack, and a closed item is its header alone. Pure, so it
//! is tested without a window; `lay_out_blocks` writes the result into the models and workspace.slint's
//! `row-top` turns it into positions.

/// One card as the layout needs it.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CardIn {
    /// Its section (block).
    pub block: usize,
    /// The first card of a service item: a panel header goes before it, with this many cards.
    pub head: Option<usize>,
    /// A card of a closed item (it takes no place).
    pub hidden: bool,
}

/// Where a card goes: its place in its block (from a new row for each item) and the item headers above it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct CardOut {
    pub pos: usize,
    pub heads: usize,
}

/// An item's panel: in block `block`, under `idx` other headers and `rows` rows of cards, `span` rows tall
/// (0: closed), headed by card `card`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Panel {
    pub block: usize,
    pub idx: usize,
    pub rows: usize,
    pub span: usize,
    pub card: usize,
}

#[derive(Debug, Default)]
pub(super) struct Layout {
    pub cards: Vec<CardOut>,
    pub panels: Vec<Panel>,
    /// Per block: rows of cards and item headers in it, and above it.
    pub rows: Vec<usize>,
    pub heads: Vec<usize>,
    pub rows_before: Vec<usize>,
    pub heads_before: Vec<usize>,
}

impl Layout {
    pub fn total_rows(&self) -> usize {
        self.rows.iter().sum()
    }
    pub fn total_heads(&self) -> usize {
        self.heads.iter().sum()
    }
}

pub(super) fn lay_out(cards: &[CardIn], blocks: usize, cols: usize) -> Layout {
    let (nb, cols) = (blocks.max(1), cols.max(1));
    let mut counts = vec![0usize; nb];
    let mut heads = vec![0usize; nb];
    let mut out = Layout { cards: Vec::with_capacity(cards.len()), ..Default::default() };
    for (i, c) in cards.iter().enumerate() {
        let b = c.block.min(nb - 1);
        if let Some(n) = c.head {
            counts[b] = counts[b].div_ceil(cols) * cols;
            heads[b] += 1;
            out.panels.push(Panel { block: b, idx: heads[b] - 1, rows: counts[b] / cols, span: if c.hidden { 0 } else { n.div_ceil(cols) }, card: i });
        }
        let pos = counts[b];
        if !c.hidden {
            counts[b] += 1;
        }
        out.cards.push(CardOut { pos, heads: heads[b] });
    }
    // A section with nothing in it has a drop box, a row of cards tall.
    for b in 0..blocks {
        if counts[b] == 0 && heads[b] == 0 {
            counts[b] = 1;
        }
    }
    let (mut rows, mut hs) = (0, 0);
    for b in 0..nb {
        out.rows_before.push(rows);
        out.heads_before.push(hs);
        rows += counts[b].div_ceil(cols);
        hs += heads[b];
    }
    out.rows = counts.iter().map(|n| n.div_ceil(cols)).collect();
    out.heads = heads;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_section_takes_one_row() {
        // Block 0 is empty, block 1 has one item of 1 card, block 2 is empty and block 3 has only a closed item.
        let cards = [CardIn { block: 1, head: Some(1), hidden: false }, CardIn { block: 3, head: Some(1), hidden: true }];
        let l = lay_out(&cards, 4, 3);
        assert_eq!(l.rows, [1, 1, 1, 0]);
        assert_eq!(l.rows_before, [0, 1, 2, 3]);
        assert_eq!(l.heads_before, [0, 0, 1, 1]);
        assert_eq!(l.cards[0], CardOut { pos: 0, heads: 1 });
        assert_eq!(lay_out(&[], 0, 3).total_rows(), 0, "a list with no sections has no drop boxes");
    }

    #[test]
    fn items_start_new_rows_and_closed_items_take_no_place() {
        // Block 0: an item of 4 cards, then a closed item of 2. Block 1: an item of 1. Three columns.
        let card = |block, head, hidden| CardIn { block, head, hidden };
        let cards = [
            card(0, Some(4), false), card(0, None, false), card(0, None, false), card(0, None, false),
            card(0, Some(2), true), card(0, None, true),
            card(1, Some(1), false),
        ];
        let l = lay_out(&cards, 2, 3);
        assert_eq!(l.cards.iter().map(|c| c.pos).collect::<Vec<_>>(), [0, 1, 2, 3, 6, 6, 0]);
        assert_eq!(l.cards[3].heads, 1);
        assert_eq!(l.cards[4].heads, 2);
        assert_eq!(l.panels[0], Panel { block: 0, idx: 0, rows: 0, span: 2, card: 0 });
        assert_eq!(l.panels[1], Panel { block: 0, idx: 1, rows: 2, span: 0, card: 4 });
        assert_eq!(l.panels[2], Panel { block: 1, idx: 0, rows: 0, span: 1, card: 6 });
        assert_eq!((l.rows.clone(), l.heads.clone()), (vec![2, 1], vec![2, 1]));
        assert_eq!((l.rows_before.clone(), l.heads_before.clone()), (vec![0, 2], vec![0, 2]));
        assert_eq!((l.total_rows(), l.total_heads()), (3, 3));
    }
}
