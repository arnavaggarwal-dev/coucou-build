// Wardrobe view — port of WardrobeView (IslandViewContent.swift). Opened with a
// right-click on Mochi or from the tray menu. Resting the pointer on a button
// tries the outfit on Mochi; a click keeps it. Below the outfits, the body
// shapes. Settings shows the same picker (settings/fork.ts). Fork: it dresses
// the focused Mochi, named in the header, unless every Mochi shares one look.

import { h } from "./dom";
import { State } from "../core/state";
import { drawWardrobeIcon } from "../mochi/skin-outfits";
import { loadUserSkins } from "../mochi/skin-loader";
import { isSkinSelection, onSkinsChange, skinLabel, skinSelections } from "../mochi/skins";
import { drawShapeIcon } from "../mochi/outfits";
import {
  OUTFIT_KEYS, OUTFIT_SELECTIONS, SHAPE_KEYS, WARDROBE_STRINGS, lookOf, parseWardrobeMode, resolveOutfit,
  seasonalOutfit, wardrobeHeader, type Outfit, type OutfitSelection,
} from "../mochi/wardrobe";
import { SHAPES, shapeOf } from "../mochi/shapes";
import type { ViewActions, ViewHost } from "./views";
import { language, t, tl } from "../i18n/i18n";

const ICON = 28;

/** What the picker reads and changes: the island's state, or the Settings window's. */
export interface WardrobeChoices {
  outfit(): OutfitSelection;
  /** The stored shape id ("" = the classic Mochi). */
  shape(): string;
  chooseOutfit(selection: OutfitSelection): void;
  chooseShape(id: string): void;
  /** The island tries an outfit on Mochi while the pointer rests on it; null ends it. */
  previewOutfit?(outfit: Outfit | null): void;
}

export interface WardrobePicker {
  /** The outfit buttons, then the shape buttons. */
  el: HTMLElement;
  /** The hovered item, else the current choice (the wardrobe header's right side). */
  note: HTMLElement;
  sync(): void;
  /** Forgets a hovered outfit (the island dropped its preview). */
  dropHover(): void;
}

/** `outfits: false` leaves the outfit buttons out (Settings shows them bigger). */
export function wardrobePicker(c: WardrobeChoices, opts: { outfits?: boolean } = {}): WardrobePicker {
  const note = h("span", { class: "wardrobe-note" });
  const outfitGrid = h("div", { class: "wardrobe-grid" });
  const shapeGrid = h("div", { class: "wardrobe-grid" });
  const el = h("div", { class: "wardrobe-picker" }, ...(opts.outfits === false ? [] : [outfitGrid]), shapeGrid);

  let hoveredOutfit: OutfitSelection | null = null;
  let hoveredShape: string | null = null;
  let drawnSeason: Outfit | null = null;
  let drawnLanguage = language();
  let drawnDpr = 0;
  const items = new Map<OutfitSelection, { button: HTMLButtonElement; canvas: HTMLCanvasElement }>();
  const shapes = new Map<string, HTMLButtonElement>();

  const updateNote = () => {
    note.textContent = hoveredShape != null
      ? t(SHAPE_KEYS[shapeOf(hoveredShape).id])
      : wardrobeHeader(hoveredOutfit, c.outfit(), new Date());
  };

  const iconCanvas = () => {
    const canvas = h("canvas");
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    canvas.width = Math.round(ICON * dpr);
    canvas.height = Math.round(ICON * dpr);
    const ctx = canvas.getContext("2d");
    ctx?.setTransform(dpr, 0, 0, dpr, 0, 0);
    return { canvas, ctx };
  };

  /** The names of the buttons: a skin carries its own, a built-in outfit is translated. */
  const nameOf = (sel: OutfitSelection) => (isSkinSelection(sel) ? skinLabel(sel) : tl(OUTFIT_KEYS[sel]));
  const drawn = new Set<OutfitSelection>();

  const addItem = (sel: OutfitSelection) => {
    const canvas = h("canvas");
    const button = h(
      "button",
      { class: "wardrobe-item", title: nameOf(sel), "aria-label": nameOf(sel) },
      canvas,
    );
    button.addEventListener("mouseenter", () => {
      hoveredOutfit = sel;
      c.previewOutfit?.(resolveOutfit(sel, new Date()));
      updateNote();
    });
    button.addEventListener("mouseleave", () => {
      if (hoveredOutfit !== sel) return;
      hoveredOutfit = null;
      c.previewOutfit?.(null);
      updateNote();
    });
    button.addEventListener("click", () => c.chooseOutfit(sel));
    items.set(sel, { button, canvas });
    outfitGrid.append(button);
  };
  for (const sel of OUTFIT_SELECTIONS) addItem(sel);

  /** The skins (shipped, and the user's folder) follow the collection: new ones appear, gone ones leave. */
  const syncSkins = () => {
    const want = new Set(skinSelections() as OutfitSelection[]);
    for (const [sel, { button }] of items) {
      if (isSkinSelection(sel) && !want.has(sel)) {
        button.remove();
        items.delete(sel);
        drawn.delete(sel);
      }
    }
    for (const sel of want) if (!items.has(sel)) addItem(sel);
  };
  syncSkins();
  onSkinsChange(() => {
    syncSkins();
    State.notify();
  });
  let lastReload = 0;

  for (const shape of SHAPES) {
    const { canvas, ctx } = iconCanvas();
    if (ctx) drawShapeIcon(ctx, ICON, shape);
    // The classic body is stored as "".
    const id = shape === SHAPES[0] ? "" : shape.id;
    const button = h(
      "button",
      { class: "wardrobe-item", title: tl(SHAPE_KEYS[shape.id]), "aria-label": tl(SHAPE_KEYS[shape.id]) },
      canvas,
    );
    button.addEventListener("mouseenter", () => {
      hoveredShape = id;
      updateNote();
    });
    button.addEventListener("mouseleave", () => {
      if (hoveredShape !== id) return;
      hoveredShape = null;
      updateNote();
    });
    button.addEventListener("click", () => c.chooseShape(id));
    shapes.set(id, button);
    shapeGrid.append(button);
  }

  /** Icons are drawn once; only "auto" changes, with the season and its badge's language. */
  const drawIcons = () => {
    const season = seasonalOutfit(new Date());
    const pending = [...items.keys()].some((sel) => !drawn.has(sel));
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    if (season === drawnSeason && drawnLanguage === language() && drawnDpr === dpr && !pending) return;
    // On a monitor of another scale every icon is drawn again, sharp and whole.
    const first = drawnSeason == null || drawnDpr !== dpr;
    drawnSeason = season;
    drawnLanguage = language();
    drawnDpr = dpr;
    for (const [sel, { canvas }] of items) {
      if (!first && sel !== "auto" && drawn.has(sel)) continue;
      drawn.add(sel);
      canvas.width = Math.round(ICON * dpr);
      canvas.height = Math.round(ICON * dpr);
      const ctx = canvas.getContext("2d");
      if (!ctx) continue;
      ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
      drawWardrobeIcon(ctx, ICON, sel, season, WARDROBE_STRINGS.autoBadge);
    }
  };

  return {
    el,
    note,
    sync() {
      // The user's folder is read again now and then while the wardrobe is open:
      // a skin dropped there shows up without restarting.
      if (State.view === "wardrobe" && Date.now() - lastReload > 3000) {
        lastReload = Date.now();
        void loadUserSkins();
      }
      drawIcons();
      const current = c.outfit();
      for (const [sel, { button }] of items) button.classList.toggle("on", sel === current);
      const shape = shapeOf(c.shape()) === SHAPES[0] ? "" : c.shape();
      for (const [id, button] of shapes) button.classList.toggle("on", id === shape);
      updateNote();
    },
    dropHover() {
      hoveredOutfit = null;
    },
  };
}

export function buildWardrobe(actions: ViewActions): ViewHost {
  const who = h("span", { class: "wardrobe-title", style: "color:var(--dim-2)" });
  const picker = wardrobePicker({
    outfit: () => lookOf(State.settings, State.focusMochi).outfit,
    shape: () => lookOf(State.settings, State.focusMochi).shape,
    chooseOutfit: (sel) => actions.chooseOutfit(sel),
    chooseShape: (id) => actions.chooseShape(id),
    previewOutfit: (outfit) => actions.previewOutfit(outfit),
  });
  const el = h(
    "div",
    { class: "view wardrobe" },
    h(
      "div",
      { class: "card" },
      h(
        "div",
        { class: "stack wardrobe-stack" },
        h("div", { class: "wardrobe-head" }, h("span", { class: "wardrobe-title", text: tl("Wardrobe") }), who, picker.note),
        picker.el,
      ),
    ),
  );

  return {
    el,
    sync() {
      // The island drops the preview when the view closes: so does the hover.
      if (State.wardrobePreview == null) picker.dropHover();
      picker.sync();
      who.textContent = parseWardrobeMode(State.settings.wardrobeMode) === "all" ? "" : State.mochiNameOf(State.focusMochi);
    },
  };
}
