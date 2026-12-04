// The Coucou window (settings.html): Flow dictation, the Notetaker and, under
// Notch, every setting of the island — the place where anything that writes to
// disk is confirmed. The window's frame and the Flow pages live in ../hub; the
// island's settings are drawn here, one Notch page at a time.

import "./settings.css";
import { Bridge, onEvent, type HookPreview, type HookStatus, type ShortcutsReport, type SubscriptionStatus } from "../core/bridge";
import { CUSTOM_SERVER_KEY, providerDef, urlExposure } from "../core/providers";
import {
  ISLAND_SHORTCUTS, SHORTCUTS, SHORTCUT_TEXT, activeKeys, displayKeys, duplicates, effective,
  recordPress, type Binding,
} from "../core/shortcuts";
import { DEFAULT_MOCHI_NAMES, DEFAULT_SETTINGS, type Settings } from "../core/state";
import { closedIsland } from "../core/closed";
import { SOUND_NAMES } from "../core/sound";
import {
  MAX_DECLARED, PILL_CATEGORIES, availablePills, chooseMainPill, isComingSoon, mainPillChoices,
  sanitizeDeclared, toggleDeclared, type PillDefinition,
} from "../core/pills";
import { h, clear } from "../views/dom";
import { drawWardrobeIcon } from "../mochi/skin-outfits";
import { loadUserSkins } from "../mochi/skin-loader";
import { isSkinSelection, onSkinsChange, skinLabel, skinSelections } from "../mochi/skins";
import {
  OUTFIT_KEYS, OUTFIT_SELECTIONS, WARDROBE_STRINGS, seasonalOutfit,
  type OutfitSelection,
} from "../mochi/wardrobe";
import { FLOW_PAGES, MAIL_PAGES, startHub, type HubContext, type PageId } from "../hub/shell";
import { normalize } from "../hub/search";
import { FLOW_PAGE_RENDERERS } from "../hub/pages";
import { claudeModelControl } from "./claude-models";
import { agentsSection } from "./agents";
import { phoneSection } from "./phone";
import { whatsappSection } from "./whatsapp";
import { updateRows, updatesListener } from "./updates";
import type { UpdateStatus } from "../core/update";
import { WHATSAPP_ID } from "../core/whatsapp";
import { colorDot } from "./colors";
import {
  forkSettingsChanged, mediaModelsSection, nameInput, wardrobeSection, type ForkContext, type OutfitChoice,
} from "./fork";
import { advanced, card, item, renderDiff, statusDot, toggle } from "./parts";
import { flowCards, openAtLaunchItem, voiceCards } from "./flow";
import {
  LANGUAGES, N_, isRtl, onLanguageChange, resolveLanguage, setLanguage, systemLanguages, t, tn,
} from "../i18n/i18n";

/** Where secrets.rs keeps the keys on this OS. */
const KEY_STORE = navigator.userAgent.includes("Windows")
  ? "Windows Credential Manager"
  : "Secret Service (GNOME Keyring, KWallet)";

let settings: Settings = { ...DEFAULT_SETTINGS };
let version = "";

const windowRoot = document.getElementById("hub")!;
/** Where the Settings page draws its layout. */
let root: HTMLElement = windowRoot;
let hub: { redraw(): void; current(): PageId } | null = null;
/** The Coucou window's context: Flow's and « OK Coucou »'s settings save through it. */
let hubCtx: HubContext | null = null;

/** How fork.ts reads and saves the settings, which are replaced on every outside save. */
const fork: ForkContext = {
  settings: () => settings,
  save: () => void save(),
};

async function save() {
  await Bridge.saveSettings(settings);
}

/** A colour was picked for a pill's Mochi (see ./colors.ts): the island follows. */
function pickColor(next: Record<string, string>) {
  settings.pillColors = next;
  void save();
}

// ── Changes to Claude Code's settings.json ────────────────────────────────────

/** One kind of change to ~/.claude/settings.json, with the words that go with it. */
interface Change {
  preview: (install: boolean) => Promise<HookPreview | null>;
  apply: (install: boolean, fingerprint: string) => Promise<string | null>;
  installText: string;
  removeText: string;
  installButton: string;
  removeButton: string;
  /** The note once written; `backup` is "" when there was no file to back up. */
  done: (backup: string) => string;
}

const HOOKS_CHANGE: Change = {
  preview: Bridge.hooksPreview,
  apply: Bridge.hooksApply,
  get installText() { return t("This is exactly what will change in your settings.json. Your own hooks are left untouched."); },
  get removeText() { return t("This removes Coucou's entries only. Your own hooks are left untouched."); },
  get installButton() { return t("Back up and write"); },
  get removeButton() { return t("Back up and remove"); },
  done: (backup) => backup
    ? t("Done. Previous settings saved as {backup}. Open a new Claude Code session to pick the hooks up.", { backup })
    : t("Done. Open a new Claude Code session to pick the hooks up."),
};

const STATUS_LINE_CHANGE: Change = {
  preview: Bridge.statusLinePreview,
  apply: Bridge.statusLineApply,
  get installText() { return t("This is exactly what will change: only the status line. If you already have one it keeps working, Coucou's relay runs it for you."); },
  get removeText() { return t("This puts your previous status line back, or removes the entry if there was none."); },
  get installButton() { return t("Back up and write"); },
  get removeButton() { return t("Back up and remove"); },
  done: (backup) => backup
    ? t("Done. Previous settings saved as {backup}. The numbers appear after the next reply of a Claude Code session.", { backup })
    : t("Done. The numbers appear after the next reply of a Claude Code session."),
};

/**
 * Shows the diff of a change in `body` and writes it only after an explicit
 * click, and only if settings.json still matches the diff that was shown.
 * `back` redraws the section; `applied` runs a moment after a successful write.
 */
async function reviewChange(
  body: HTMLElement,
  change: Change,
  install: boolean,
  back: () => void,
  applied: () => void,
) {
  let preview;
  try {
    preview = await change.preview(install);
  } catch (err) {
    // An unreadable or invalid settings.json stops here rather than being
    // treated as empty and written over.
    clear(body);
    body.append(
      h("div", { class: "notice err", text: String(err).replace(/^Error:\s*/, "") }),
      h("div", { class: "row" }, h("button", { text: t("Back"), onclick: back })),
    );
    return;
  }
  if (!preview) return;
  clear(body);
  body.append(
    h("div", { class: "hint", text: install ? change.installText : change.removeText }),
    renderDiff(preview.diff),
    h("div", { class: "row" },
      h("span", {
        class: "path",
        text: preview.backup
          ? t("Backup → {path}", { path: preview.backup })
          : t("No settings.json yet — nothing to back up."),
      }),
    ),
  );
  const confirm = h("button", {
    class: install ? "primary" : "danger",
    text: install ? change.installButton : change.removeButton,
  });
  confirm.addEventListener("click", async () => {
    confirm.disabled = true;
    try {
      const backup = await change.apply(install, preview.fingerprint);
      clear(body);
      body.append(h("div", { class: "notice ok", text: change.done(backup ?? "") }));
      window.setTimeout(applied, 2600);
    } catch (err) {
      confirm.disabled = false;
      body.append(h("div", { class: "notice err", text: t("Could not write: {error}", { error: String(err) }) }));
    }
  });
  body.append(h("div", { class: "row" }, confirm, h("button", { text: t("Cancel"), onclick: back })));
}

// ── Claude Code section ───────────────────────────────────────────────────────

function claudeSection(status: HookStatus): HTMLElement {
  const body = h("div", { style: "display:flex;flex-direction:column;gap:12px" });
  const section = h(
    "section",
    {},
    h("h2", {}, statusDot(status.installed), h("span", { text: "Claude Code" })),
    body,
  );

  const redraw = () => {
    clear(body);
    draw();
  };
  const rebuild = async () => {
    const fresh = await Bridge.hooksStatus();
    if (fresh) Object.assign(status, fresh);
    redraw();
    const head = section.querySelector("h2")!;
    clear(head);
    head.append(statusDot(status.installed), h("span", { text: "Claude Code" }));
  };

  function draw() {
    body.append(
      h("div", {
        class: "hint",
        text: status.installed
          ? t("Coucou is hooked into your Claude Code sessions. Tool calls, questions and permission requests show up in the island, and you can answer them there.")
          : t("Install the hooks to see your Claude Code sessions in the island and approve permissions without leaving what you are doing."),
      }),
    );

    if (!status.hookReady) {
      body.append(h("div", {
        class: "notice warn",
        text: t("coucou-hook.exe is not in place yet. Restart Coucou; if it still fails, build it with `cargo build -p coucou-hook`."),
      }));
    }
    if (status.relayError) {
      body.append(h("div", {
        class: "notice warn",
        text: t("The hook relay could not start ({error}). Hooks will not reach Coucou.", { error: status.relayError }),
      }));
    }

    const actions = h("div", { class: "row" });
    const install = h("button", {
      class: "primary",
      text: status.installed ? t("Reinstall hooks…") : t("Install hooks…"),
      onclick: () => void reviewChange(body, HOOKS_CHANGE, true, redraw, () => void rebuild()),
    });
    // Writing hook commands that point at a relay which isn't there would give
    // every Claude Code session a broken hook and nothing to show for it.
    if (!status.hookReady) {
      install.disabled = true;
      install.title = t("The relay isn't installed yet.");
    }
    actions.append(install);
    if (status.installed) {
      actions.append(h("button", {
        class: "danger",
        text: t("Uninstall hooks…"),
        onclick: () => void reviewChange(body, HOOKS_CHANGE, false, redraw, () => void rebuild()),
      }));
    }
    body.append(
      actions,
      // Where things live: wanted when something goes wrong, not every day.
      advanced(
        h("div", { class: "row" },
          h("label", { text: "settings.json" }),
          h("span", { class: "path", text: status.settingsPath }),
        ),
        h("div", { class: "row" },
          h("label", { text: t("Relay") }),
          h("span", { class: "path", text: status.hookPath }),
          statusDot(status.hookReady),
        ),
      ),
    );
  }

  draw();
  void onEvent<string | null>("pipe-error", (err) => {
    if (!section.isConnected) return;
    status.relayError = err ?? null;
    redraw();
  });
  return section;
}

// ── Plan usage section ────────────────────────────────────────────────────────

/**
 * The 5-hour and weekly limits in the island's header. They come from Claude
 * Code's status line, so the relay has to be the status line first: turning the
 * switch on without it starts the install, and the switch only stays on once
 * that has been confirmed. A status line the user had keeps working.
 */
const PLAN_SETTINGS_TEXT = {
  get claude() { return t("Shows your Claude plan usage (5-hour and weekly limits) in the island's header. Coucou adds a status line relay in ~/.claude/settings.json. If you already have a status line, it keeps working as before. Pro and Max plans only."); },
  get claudeCli() { return t("The numbers come from the Claude Code command-line tool. The Claude desktop app does not report them, so the gauge stays empty if you only use the desktop app."); },
  get showClaude() { return t("Show in notch"); },
  get showClaudeCompact() { return t("Show in compact island"); },
  get codex() { return t("Shows your Codex plan usage (weekly limit and free resets left) in the island's header. Coucou asks the Codex CLI (codex app-server) when the pill shows; nothing is installed. Codex must be signed in with ChatGPT."); },
  get showCodex() { return t("Show Codex plan in the notch"); },
};

function planSection(status: HookStatus): HTMLElement {
  const body = h("div", { style: "display:flex;flex-direction:column;gap:12px" });
  const section = h("section", {}, h("h2", {}, h("span", { text: t("Plan usage") })), body);

  const redraw = () => {
    clear(body);
    draw();
  };
  const rebuild = async () => {
    const fresh = await Bridge.hooksStatus();
    if (fresh) Object.assign(status, fresh);
    settings.planRelayInstalled = status.planRelayInstalled;
    // Cancelled or failed: a switch that was waiting for the install falls back.
    if (!status.planRelayInstalled) {
      settings.showPlanInNotch = false;
      settings.showPlanInCompactIsland = false;
    }
    redraw();
  };

  function draw() {
    // The switch shows "on" while the install it asked for is being reviewed.
    const sw = toggle(settings.showPlanInNotch, (on) => {
      if (!on) {
        settings.showPlanInNotch = false;
        void save();
      } else if (status.planRelayInstalled) {
        settings.showPlanInNotch = true;
        void save();
      } else {
        // Turned on before the relay is in: install it first; it stays on once confirmed.
        void reviewChange(body, STATUS_LINE_CHANGE, true, () => void rebuild(), () => {
          settings.planRelayInstalled = true;
          settings.showPlanInNotch = true;
          void save().then(rebuild);
        });
      }
    });
    const swCompact = toggle(settings.showPlanInCompactIsland, (on) => {
      if (!on) {
        settings.showPlanInCompactIsland = false;
        void save();
      } else if (status.planRelayInstalled) {
        settings.showPlanInCompactIsland = true;
        void save();
      } else {
        void reviewChange(body, STATUS_LINE_CHANGE, true, () => void rebuild(), () => {
          settings.planRelayInstalled = true;
          settings.showPlanInCompactIsland = true;
          void save().then(rebuild);
        });
      }
    });
    body.append(
      item(PLAN_SETTINGS_TEXT.showClaude, `${PLAN_SETTINGS_TEXT.claude} ${PLAN_SETTINGS_TEXT.claudeCli}`, sw),
      item(PLAN_SETTINGS_TEXT.showClaudeCompact, null, swCompact),
      // Codex: nothing to install, Coucou asks the Codex CLI when the pill shows.
      item(PLAN_SETTINGS_TEXT.showCodex, PLAN_SETTINGS_TEXT.codex,
        toggle(settings.showCodexPlanInNotch, (on) => {
          settings.showCodexPlanInNotch = on;
          void save();
        }),
      ),
      // The switch above installs the relay when it needs to; by hand is for fixing things.
      advanced(
        h("div", { class: "row" },
          h("label", { text: t("Relay") }),
          statusDot(status.planRelayInstalled),
          h("span", { class: "hint", text: status.planRelayInstalled ? t("installed") : t("not installed") }),
          h("span", { class: "spacer" }),
          status.planRelayInstalled
            ? h("button", {
                class: "danger",
                text: t("Uninstall relay…"),
                onclick: () => void reviewChange(body, STATUS_LINE_CHANGE, false, redraw, () => void rebuild()),
              })
            : h("button", {
                text: t("Install relay…"),
                onclick: () => void reviewChange(body, STATUS_LINE_CHANGE, true, redraw, () => void rebuild()),
              }),
        ),
      ),
    );
  }

  draw();
  return section;
}

// ── Your AI subscriptions ─────────────────────────────────────────────────────

/** The plan people know, by provider. */
const SUBSCRIPTION_NAMES: Record<string, string> = {
  anthropic: "Claude", google: "Google Gemini", openai: "ChatGPT", cursor: "Cursor", copilot: "GitHub Copilot",
};

/**
 * One switch per provider (cli_relay.rs): on, the chat goes through its
 * official terminal tool, signed in with the user's own account; off, through
 * its API key. Says whether the tool is installed and how to sign in.
 */
function subscriptionsSection(): HTMLElement {
  const list = h("div", { style: "display:flex;flex-direction:column;gap:12px" });
  const draw = (rows: SubscriptionStatus[]) => {
    clear(list);
    for (const row of rows) {
      const p = providerDef(row.provider);
      const sw = toggle(row.on, (on) => {
        void Bridge.subscriptionSet(row.provider, on).then((next) => {
          if (next) draw(next);
        });
      });
      const lines: HTMLElement[] = [];
      if (row.installed) {
        lines.push(h("div", { class: "hint", style: "color:#22c55e", text: t("{tool} found ✓", { tool: row.tool }) }));
        lines.push(h("div", {
          class: "hint",
          text: t("Not signed in yet? Run this once in a terminal: {command}", { command: row.signIn }),
        }));
      } else {
        lines.push(h("div", { class: "row" },
          h("span", { class: "hint", text: t("{tool} not found.", { tool: row.tool }) }),
          h("button", { text: t("Install it"), onclick: () => void Bridge.openUrl(row.installUrl) }),
        ));
      }
      if (!row.subscriptionOnly && !row.on) {
        lines.push(h("div", { class: "hint", text: t("Off: the chat uses your API key below.") }));
      }
      list.append(h("div", {},
        h("div", { class: "row" },
          h("i", { class: "dot", style: `background:${p.accent}` }),
          h("label", { text: SUBSCRIPTION_NAMES[row.provider] ?? p.name }),
          sw,
        ),
        ...lines,
      ));
    }
  };
  void Bridge.subscriptionStatus().then((rows) => draw(rows ?? []));
  return h(
    "section",
    {},
    h("h2", { text: t("Your AI subscriptions") }),
    h("div", {
      class: "hint",
      text: t("Chat on the plan you already pay for. Coucou asks your AI's official terminal tool, signed in with your own account: it never sees your password or your key."),
    }),
    list,
  );
}

// ── Claude API section ────────────────────────────────────────────────────────

/** The state line under Claude: the key, else Claude Code (switched on above), else what is missing. */
function apiState(hasKey: boolean, relay: boolean): string {
  if (hasKey) return t("Key saved in the {store}.", { store: KEY_STORE });
  return relay
    ? t("No key: the chat can go through your Claude subscription above.")
    : t("No key yet — the chat needs one.");
}

function apiSection(hasKey: boolean, relay: boolean): HTMLElement {
  const dot = statusDot(hasKey || relay);
  const state = h("span", { class: "hint", text: apiState(hasKey, relay) });

  const field = h("input", {
    type: "password",
    placeholder: hasKey ? `••••••••••••  ${t("(stored)")}` : "sk-ant-...",
    style: "flex:1 1 auto;min-width:0",
    autocomplete: "off",
    spellcheck: "false",
  }) as HTMLInputElement;

  const saveBtn = h("button", { class: "primary", text: t("Save key") });
  const clearBtn = h("button", { class: "danger", text: t("Remove") });
  const feedback = h("div", {});

  async function refresh() {
    const present = (await Bridge.secretPresent("anthropic-api-key")) ?? false;
    const ready = (await Bridge.claudeReady()) ?? false;
    dot.style.background = ready ? "#22c55e" : "#f4505e";
    state.textContent = apiState(present, ready && !present);
    field.placeholder = present ? `••••••••••••  ${t("(stored)")}` : "sk-ant-...";
    clearBtn.style.display = present ? "" : "none";
    void model.reload(present);
  }

  saveBtn.addEventListener("click", async () => {
    const value = field.value.trim();
    if (!value) return;
    clear(feedback);
    try {
      await Bridge.secretSet("anthropic-api-key", value);
      field.value = "";
      feedback.append(h("div", { class: "notice ok", text: t("Saved. It never touches disk.") }));
      await refresh();
    } catch (err) {
      feedback.append(h("div", { class: "notice err", text: t("Could not save: {error}", { error: String(err) }) }));
    }
  });

  clearBtn.addEventListener("click", async () => {
    clear(feedback);
    try {
      await Bridge.secretClear("anthropic-api-key");
      feedback.append(h("div", { class: "notice ok", text: t("Key removed.") }));
      await refresh();
    } catch (err) {
      feedback.append(h("div", { class: "notice err", text: t("Could not remove: {error}", { error: String(err) }) }));
    }
  });

  const model = claudeModelControl(() => settings.model, async (value) => {
    await Bridge.saveSettings({ ...settings, model: value });
    settings.model = value;
  });
  void model.reload(hasKey);

  clearBtn.style.display = hasKey ? "" : "none";

  return h(
    "section",
    {},
    h("h2", {}, dot, h("span", { text: "Claude" })),
    state,
    h("div", { class: "row" }, h("label", { text: t("API key") }), field, saveBtn, clearBtn),
    model.element,
    feedback,
  );
}

// ── Active pills section ──────────────────────────────────────────────────────

/**
 * The tools you use (Mac 0.1.1–0.1.2): pick the main workspace tool, which is
 * always on and takes no slot, and declare the agents and chat providers you
 * want as pills. Services are declared in Integrations below, next to their keys.
 */
function activePillsSection(connected: Record<string, boolean>): HTMLElement {
  const slots = h("div", { class: "hint" });
  const main = h("select", {}) as HTMLSelectElement;
  for (const def of mainPillChoices()) main.append(h("option", { value: def.id, text: def.name }));
  main.addEventListener("change", () => {
    const next = chooseMainPill(settings, main.value);
    if (!next) return;
    settings.mainPill = next.mainPill;
    settings.activeIntegrations = next.activeIntegrations;
    declaredChanged();
  });
  const groups = h("div", { style: "display:flex;flex-direction:column;gap:12px" });

  /** Why a pill would show nothing yet, as on the Mac's row. */
  function hint(def: PillDefinition): string | null {
    if (isComingSoon(def.id)) return t("Coming soon");
    if (def.connect.kind === "hooks" && !connected[def.id]) return t("Hooks not installed");
    if (def.connect.kind === "key" && !connected[def.id]) return t("Key not configured");
    if (def.connect.kind === "server" && !settings[def.connect.field]) return t("Not connected");
    return null;
  }

  function row(def: PillDefinition): HTMLElement {
    const isMain = def.id === settings.mainPill;
    const on = settings.activeIntegrations.includes(def.id);
    const full = !isMain && !on && settings.activeIntegrations.length >= MAX_ACTIVE;
    const el = h("div", { class: full ? "pill-row full" : "pill-row" },
      colorDot(def, "width:10px;height:10px", () => settings.pillColors, pickColor),
      h("span", { class: "name", text: def.name }),
    );
    if (isMain) {
      el.append(h("span", { class: "state", text: t("Main") }));
      return el;
    }
    const why = hint(def);
    el.append(h("span", { class: "state", text: why ?? "" }));
    const sw = h("button", {
      class: on ? "switch on" : "switch", role: "switch", "aria-checked": String(on), "aria-label": def.name,
    }) as HTMLButtonElement;
    sw.disabled = full;
    sw.addEventListener("click", () => {
      const next = toggleDeclared(settings, def.id);
      if (!next) return;
      settings.activeIntegrations = next;
      declaredChanged();
    });
    el.append(sw);
    return el;
  }

  function draw() {
    const used = settings.activeIntegrations.length;
    slots.textContent = t("{used}/{max} slots in use — the main tool doesn't take one.", { used, max: MAX_ACTIVE });
    slots.classList.toggle("full", used >= MAX_ACTIVE);
    main.value = settings.mainPill;
    clear(groups);
    for (const cat of PILL_CATEGORIES) {
      if (cat.id === "service") continue;
      const pills = availablePills().filter((p) => p.category === cat.id);
      if (pills.length === 0) continue;
      groups.append(h("div", { class: "pill-group" }, h("h3", { text: t(cat.title) }), ...pills.map(row)));
    }
  }
  declaredViews.push(draw);
  draw();

  return h(
    "section",
    {},
    h("h2", {}, h("span", { text: t("Active pills") })),
    h("div", { class: "hint", text: t("Choose the tools you use. Coucou only shows what you declare here.") }),
    item(t("Main tool"), slots, main),
    groups,
  );
}

// ── Chat providers section ────────────────────────────────────────────────────

const CHAT_STRINGS = {
  get providersTitle() { return t("Chat providers"); },
  get providersHint() { return t("Chat with Google AI, OpenAI or OpenRouter instead of Claude: add a key here, then click the model name above the chat box to switch provider and model. Keys stay in the system keychain. These providers get no web search and no tools: they can answer, never act on this computer."); },
  get stored() { return `••••••••  ${t("(stored)")}`; },
  get save() { return t("Save"); },
  get remove() { return t("Remove"); },
  get localTitle() { return t("Local models"); },
  get localHint() { return t("Chat with a model you run yourself: Ollama or LM Studio (leave the address empty for the usual one on this computer), or any server that speaks the OpenAI API, such as vLLM or llama.cpp. Once connected, pick it above the chat box."); },
  get connect() { return t("Connect"); },
  get connecting() { return t("Connecting…"); },
  get disconnect() { return t("Disconnect"); },
  get useInChat() { return t("Use in chat"); },
  get inUse() { return t("In use"); },
  get keyOptional() { return t("API key (optional)"); },
  get localOnly() { return t("Nothing leaves your PC: the server runs on this computer."); },
  get remote() { return t("This address is another machine: what you ask is sent to it."); },
  get remoteHttp() { return t("This address is another machine, over plain http: what you ask travels unencrypted."); },
  get keyOverHttp() { return t("Warning: the key would be sent unencrypted (http://) to another machine. Use https://, or a server on this computer."); },
  get invalid() { return t("Not a valid http:// or https:// address."); },
  noModels: (name: string) => t("No models yet. Download one in {name} first.", { name }),
  models: (n: number) => tn("{count} model", "{count} models", n),
};

interface CloudDef {
  id: "google" | "openai" | "openrouter";
  name: string;
  placeholder: string;
  where: string;
}

const CLOUD: CloudDef[] = [
  { id: "google", name: "Google AI", placeholder: "AIza…", where: "aistudio.google.com" },
  { id: "openai", name: "OpenAI", placeholder: "sk-…", where: "platform.openai.com" },
  { id: "openrouter", name: "OpenRouter", placeholder: "sk-or-…", where: "openrouter.ai/keys" },
];

function chatProvidersSection(
  present: Record<string, boolean>,
  keyChanged: (key: string, on: boolean) => void,
): HTMLElement {
  const list = h("div", { style: "display:flex;flex-direction:column;gap:8px" });
  const feedback = h("div", {});
  const say = (cls: string, text: string) => {
    clear(feedback);
    feedback.append(h("div", { class: `notice ${cls}`, text }));
  };
  for (const def of CLOUD) {
    const p = providerDef(def.id);
    const key = p.key!;
    const input = h("input", {
      type: "password",
      placeholder: present[key] ? CHAT_STRINGS.stored : def.placeholder,
      autocomplete: "off",
      spellcheck: "false",
      style: "flex:1 1 auto;min-width:0",
    }) as HTMLInputElement;
    const dotEl = statusDot(present[key] ?? false);
    const saveBtn = h("button", { text: CHAT_STRINGS.save });
    const removeBtn = h("button", { class: "danger", text: CHAT_STRINGS.remove });
    const refresh = () => {
      input.placeholder = present[key] ? CHAT_STRINGS.stored : def.placeholder;
      dotEl.style.background = present[key] ? "#22c55e" : "#f4505e";
      removeBtn.style.display = present[key] ? "" : "none";
    };
    saveBtn.addEventListener("click", async () => {
      const value = input.value.trim();
      if (!value) return;
      try {
        await Bridge.secretSet(key, value);
        present[key] = true;
        input.value = "";
        keyChanged(key, true);
        say("ok", t("Saved. It never touches disk."));
      } catch (err) {
        dotEl.style.background = "#f5a524";
        say("err", t("Could not save: {error}", { error: String(err) }));
        return;
      }
      refresh();
    });
    removeBtn.addEventListener("click", async () => {
      try {
        await Bridge.secretClear(key);
        present[key] = false;
        keyChanged(key, false);
        say("ok", t("Key removed."));
      } catch (err) {
        dotEl.style.background = "#f5a524";
        say("err", t("Could not remove: {error}", { error: String(err) }));
        return;
      }
      refresh();
    });
    refresh();
    list.append(
      h("div", { class: "row" },
        h("label", {},
          h("i", { class: "dot", style: `background:${p.accent};margin-right:8px` }),
          h("span", { text: def.name }),
        ),
        input, saveBtn, removeBtn, dotEl,
      ),
      h("div", { class: "hint row-hint", text: t("Key from {site}", { site: def.where }) }),
    );
  }
  return h(
    "section",
    {},
    h("h2", {}, h("span", { text: CHAT_STRINGS.providersTitle })),
    h("div", { class: "hint", text: CHAT_STRINGS.providersHint }),
    list,
    feedback,
  );
}

// ── Local models section ──────────────────────────────────────────────────────

type LocalId = "ollama" | "lmstudio" | "custom";

/** Redraws the local models section after a change made elsewhere (the island). */
let localRedraw: (() => void) | null = null;

const LOCAL: Record<LocalId, { name: string; usual: string }> = {
  ollama: { name: "Ollama", usual: "http://127.0.0.1:11434" },
  lmstudio: { name: "LM Studio", usual: "http://127.0.0.1:1234" },
  // No usual address: any server that speaks the OpenAI API.
  custom: { name: N_("OpenAI-compatible"), usual: "" },
};

/** What an address means for the user's data, as a hint line. */
function exposureNotice(url: string, withKey: boolean): HTMLElement | null {
  switch (urlExposure(url)) {
    case "local":
      return h("div", { class: "hint", text: CHAT_STRINGS.localOnly });
    case "remote":
      return h("div", { class: "hint", text: CHAT_STRINGS.remote });
    case "remote-http":
      return withKey
        ? h("div", { class: "notice warn", text: CHAT_STRINGS.keyOverHttp })
        : h("div", { class: "hint", text: CHAT_STRINGS.remoteHttp });
    case "invalid":
      return url.trim() ? h("div", { class: "notice err", text: CHAT_STRINGS.invalid }) : null;
  }
}

function localSection(customKey: boolean): HTMLElement {
  const body = h("div", { style: "display:flex;flex-direction:column;gap:14px" });
  const section = h(
    "section",
    {},
    h("h2", {}, h("span", { text: CHAT_STRINGS.localTitle })),
    h("div", { class: "hint", text: CHAT_STRINGS.localHint }),
    body,
  );
  // Any OpenAI-compatible server is for the few who run one: folded away
  // unless it is connected. The fold stays as the user left it across redraws.
  const custom = advanced();
  const customBody = custom.lastElementChild!;
  const redraw = () => {
    clear(body);
    clear(customBody);
    for (const id of Object.keys(LOCAL) as LocalId[]) {
      (id === "custom" ? customBody : body).append(serverBlock(id));
    }
    if (settings.customUrl) custom.open = true;
    body.append(custom);
  };

  function serverBlock(id: LocalId): HTMLElement {
    const def = LOCAL[id];
    const p = providerDef(id);
    const field = p.urlField!;
    const connected = settings[field] !== "";
    const status = h("div", {});
    const exposure = h("div", {});
    const label = h("label", {},
      h("i", { class: "dot", style: `background:${p.accent};margin-right:8px` }),
      h("span", { text: t(def.name) }),
    );
    const block = h("div", { style: "display:flex;flex-direction:column;gap:6px" });

    if (connected) {
      const inUse = settings.chatProvider === id;
      const use = h("button", { class: inUse ? "" : "primary", text: inUse ? CHAT_STRINGS.inUse : CHAT_STRINGS.useInChat });
      use.disabled = inUse;
      use.addEventListener("click", () => {
        settings.chatProvider = id;
        void save().then(redraw);
      });
      const disconnect = h("button", { class: "danger", text: CHAT_STRINGS.disconnect });
      disconnect.addEventListener("click", async () => {
        settings[field] = "";
        if (settings.chatProvider === id) settings.chatProvider = "anthropic";
        if (id === "custom") {
          await Bridge.secretClear(CUSTOM_SERVER_KEY).catch(() => {});
          customKey = false;
        }
        await save();
        redraw();
      });
      block.append(
        h("div", { class: "row" }, label, h("span", { class: "path", text: settings[field] }), statusDot(true), use, disconnect),
        status,
      );
      exposure.append(exposureNotice(settings[field], id === "custom" && customKey) ?? "");
      block.append(exposure);
      return block;
    }

    const input = h("input", {
      type: "text",
      placeholder: def.usual || "https://llm.example.com",
      style: "flex:1 1 auto;min-width:0",
      spellcheck: "false",
      autocomplete: "off",
    }) as HTMLInputElement;
    // A custom server may want a key; it goes to the keychain, never to settings.json.
    const key = h("input", {
      type: "password",
      placeholder: customKey ? CHAT_STRINGS.stored : CHAT_STRINGS.keyOptional,
      style: "flex:1 1 auto;min-width:0",
      autocomplete: "off",
      spellcheck: "false",
    }) as HTMLInputElement;
    const connect = h("button", { class: "primary", text: CHAT_STRINGS.connect });

    const showExposure = () => {
      clear(exposure);
      const withKey = id === "custom" && (customKey || key.value.trim() !== "");
      const notice = exposureNotice(input.value || def.usual, withKey);
      if (notice) exposure.append(notice);
    };
    input.addEventListener("input", showExposure);
    key.addEventListener("input", showExposure);

    connect.addEventListener("click", async () => {
      connect.disabled = true;
      clear(status);
      status.append(h("div", { class: "hint", text: CHAT_STRINGS.connecting }));
      try {
        if (id === "custom" && key.value.trim()) {
          // Stored with this address: the key is only ever sent there.
          await Bridge.localSetKey(input.value || def.usual, key.value.trim());
          key.value = "";
          customKey = true;
        }
        const server = await Bridge.localConnect(id, input.value);
        if (!server.models.length) {
          clear(status);
          status.append(h("div", { class: "notice err", text: CHAT_STRINGS.noModels(t(def.name)) }));
        } else {
          settings[field] = server.url;
          if (!server.models.includes(settings.chatModels[id] ?? "")) {
            settings.chatModels = { ...settings.chatModels, [id]: server.models[0] };
          }
          await save();
          redraw();
          return;
        }
      } catch (err) {
        clear(status);
        status.append(h("div", { class: "notice err", text: String(err).replace(/^Error:\s*/, "") }));
      }
      connect.disabled = false;
    });

    block.append(h("div", { class: "row" }, label, input, connect));
    if (id === "custom") block.append(h("div", { class: "row" }, h("label", { text: "" }), key));
    block.append(status, exposure);
    showExposure();
    return block;
  }

  redraw();
  localRedraw = redraw;
  return section;
}

// ── Integrations section ──────────────────────────────────────────────────────

interface IntegrationDef {
  id: string;
  name: string;
  color: string;
  /** Credential Manager keys, in the order they are shown. */
  fields: { key: string; label: string; placeholder: string; secret: boolean }[];
  /** What the key needs, shown under its field. */
  hint?: string;
}

const INTEGRATIONS: IntegrationDef[] = [
  { id: "integration_stripe", name: "Stripe", color: "#0570DE",
    fields: [{ key: "stripe-api-key", label: N_("Secret key"), placeholder: "sk_live_…", secret: true }] },
  { id: "integration_github", name: "GitHub", color: "#F4505E",
    fields: [{ key: "github-token", label: N_("Token"), placeholder: "ghp_…", secret: true }],
    hint: N_("Classic token with the repo scope, or fine-grained with read access to Pull requests, Commit statuses and Actions.") },
  { id: "integration_gitlab", name: "GitLab", color: "#FC6D26",
    fields: [
      { key: "gitlab-url", label: N_("Instance URL"), placeholder: "https://gitlab.com", secret: false },
      { key: "gitlab-token", label: N_("Token"), placeholder: "glpat-…", secret: true },
    ],
    hint: N_("Personal access token with read_api and read_user scopes.") },
  { id: "integration_gitea", name: "Gitea", color: "#609926",
    fields: [
      { key: "gitea-url", label: N_("Instance URL"), placeholder: "https://gitea.example.com", secret: false },
      { key: "gitea-token", label: N_("Token"), placeholder: "…", secret: true },
    ] },
  { id: "integration_vercel", name: "Vercel", color: "#7C5CFF",
    fields: [{ key: "vercel-token", label: N_("Token"), placeholder: "…", secret: true }] },
  { id: "integration_n8n", name: "n8n", color: "#F29B38",
    fields: [
      { key: "n8n-url", label: N_("Instance URL"), placeholder: "https://n8n.example.com", secret: false },
      { key: "n8n-api-key", label: N_("API key"), placeholder: "…", secret: true },
    ] },
  { id: "integration_resend", name: "Resend", color: "#22C55E",
    fields: [{ key: "resend-api-key", label: N_("API key"), placeholder: "re_…", secret: true }] },
  { id: "integration_notion", name: "Notion", color: "#8C8C8C",
    fields: [{ key: "notion-api-key", label: N_("Integration token"), placeholder: "ntn_…", secret: true }] },
  { id: "integration_calcom", name: "Cal.com", color: "#C9956A",
    fields: [{ key: "calcom-api-key", label: N_("API key"), placeholder: "cal_…", secret: true }] },
  // Nothing to enter: Spotify is read from the OS (src-tauri/src/spotify.rs).
  { id: "integration_spotify", name: "Spotify", color: "#1DB954", fields: [] },
  // Nothing to enter either: the Windows media controls (Windows only, music.rs).
  { id: "integration_music", name: "Music", color: "#FA2D48", fields: [] },
];

const MAX_ACTIVE = MAX_DECLARED;

/** Everything that shows the declared pills, redrawn when any of them changes. */
const declaredViews: (() => void)[] = [];

function declaredChanged() {
  for (const redraw of declaredViews) redraw();
  void save();
}

function integrationsSection(present: Record<string, boolean>): HTMLElement {
  const note = h("div", { class: "hint" });
  const list = h("div", { class: "integration-list" });

  function updateNote() {
    const used = settings.activeIntegrations.length;
    note.textContent = t("Pick up to {max} pills to show next to Mochi — {used}/{max} in use. Keys are stored in the {store}, never on disk.", { max: MAX_ACTIVE, used, store: KEY_STORE });
  }
  declaredViews.push(updateNote);

  const offered = new Set(availablePills().map((p) => p.id));
  for (const def of INTEGRATIONS.filter((d) => offered.has(d.id))) {
    const active = settings.activeIntegrations.includes(def.id);
    const sw = h("button", {
      class: active ? "switch on" : "switch", role: "switch", "aria-checked": String(active), "aria-label": def.name,
    });
    sw.addEventListener("click", () => {
      const on = settings.activeIntegrations.includes(def.id);
      if (on) {
        settings.activeIntegrations = settings.activeIntegrations.filter((x) => x !== def.id);
      } else {
        if (settings.activeIntegrations.length >= MAX_ACTIVE) return;
        settings.activeIntegrations = [...settings.activeIntegrations, def.id];
      }
      sw.classList.toggle("on", !on);
      sw.setAttribute("aria-checked", String(!on));
      declaredChanged();
    });

    const rows = h("div", { style: "display:flex;flex-direction:column;gap:6px;flex:1 1 auto;min-width:0" });
    // This coloured Mochi's name first, then its keys.
    rows.append(
      h("div", { class: "row" },
        h("label", { style: "min-width:104px", text: "Mochi's name" }),
        nameInput(settings.mochiNames?.[def.id] ?? "", DEFAULT_MOCHI_NAMES[def.id] ?? def.name, (v) => {
          const names = { ...(settings.mochiNames ?? {}) };
          if (v) names[def.id] = v;
          else delete names[def.id];
          settings.mochiNames = names;
        }, fork.save),
      ),
    );
    if (def.id === "integration_music") {
      rows.append(h("div", {
        class: "hint",
        text: "No key needed: shows what plays in Spotify, Apple Music, YouTube Music or any other player in the Windows media controls, with play/pause and skip. Mochi dances to music (not to browser videos).",
      }));
    }
    for (const field of def.fields) {
      const input = h("input", {
        type: field.secret ? "password" : "text",
        placeholder: present[field.key] ? CHAT_STRINGS.stored : field.placeholder,
        autocomplete: "off",
        spellcheck: "false",
        style: "flex:1 1 auto;min-width:0",
      }) as HTMLInputElement;
      const saveBtn = h("button", { text: t("Save") });
      const dotEl = statusDot(present[field.key] ?? false);
      saveBtn.addEventListener("click", async () => {
        const value = input.value.trim();
        try {
          await Bridge.secretSet(field.key, value);
          present[field.key] = value.length > 0;
          input.value = "";
          input.placeholder = value ? CHAT_STRINGS.stored : field.placeholder;
          dotEl.style.background = value ? "#22c55e" : "#f4505e";
          setState();
        } catch {
          dotEl.style.background = "#f5a524";
        }
      });
      rows.append(
        h("div", { class: "row" },
          h("label", { style: "min-width:104px", text: t(field.label) }),
          input, saveBtn, dotEl,
        ),
      );
    }

    if (def.hint) rows.append(h("div", { class: "hint", text: t(def.hint) }));
    if (def.id === "integration_spotify") {
      // As on the Mac's row: said only when there is no Spotify to launch.
      const hint = h("div", { class: "hint", style: "padding-top:5px" });
      rows.append(hint);
      void Bridge.spotifyInstalled().then((ok) => {
        hint.textContent = ok === false ? t("Not installed") : "";
      });
    }

    // One line per service; its Mochi's name and keys fold out on a click.
    const state = h("span", { class: "state" });
    function setState() {
      const missing = def.fields.some((f) => !present[f.key]);
      state.textContent = missing ? t("Key not configured") : "";
    }
    setState();
    list.append(
      h("div", { class: "integration" },
        colorDot(def, "", () => settings.pillColors, pickColor),
        h("details", { class: "disclosure" },
          h("summary", {}, h("span", { class: "name", text: def.name }), state),
          h("div", { class: "disclosure-body" }, rows),
        ),
        sw,
      ),
    );
  }

  updateNote();
  return h("section", {}, h("h2", {}, h("span", { text: t("Integrations") })), note, list);
}

/** WhatsApp (experimental), under the other integrations: its pill is turned on from its own switch. */
function whatsappSections(): HTMLElement[] {
  if (!availablePills().some((p) => p.id === WHATSAPP_ID)) return [];
  return [whatsappSection({
    toggle,
    maxPills: MAX_ACTIVE,
    pillActive: () => settings.activeIntegrations.includes(WHATSAPP_ID),
    setPill: (on) => {
      const has = settings.activeIntegrations.includes(WHATSAPP_ID);
      if (on && !has && settings.activeIntegrations.length < MAX_ACTIVE) {
        settings.activeIntegrations = [...settings.activeIntegrations, WHATSAPP_ID];
      } else if (!on && has) {
        settings.activeIntegrations = settings.activeIntegrations.filter((x) => x !== WHATSAPP_ID);
      } else {
        return;
      }
      declaredChanged();
    },
  })];
}

// ── General section ───────────────────────────────────────────────────────────

/**
 * Puts the General fields back in line with the settings after a change made
 * elsewhere (the island's own settings change sound, volume and auto-close).
 */
let generalSync: (() => void) | null = null;

/** Shows a switch made by toggle() as on or off, without calling its onChange. */
function setSwitch(el: HTMLElement, on: boolean) {
  el.classList.toggle("on", on);
  el.setAttribute("aria-checked", String(on));
}

function generalSection() {
  const volume = h("input", {
    type: "range", min: "0", max: "0.2", step: "0.005",
    value: String(settings.soundVolume),
  }) as HTMLInputElement;
  volume.addEventListener("input", () => {
    settings.soundVolume = Number(volume.value);
    void save();
  });

  // Your own sounds: the folder, a reload, and how many are replaced.
  const customCount = h("span", { class: "hint" });
  const countCustom = () =>
    void Bridge.customSounds(SOUND_NAMES).then((own) => {
      const n = own?.length ?? 0;
      customCount.textContent = n > 0 ? t("{0} custom", { 0: n }) : "";
    });
  countCustom();
  const soundsFolder = h("button", { text: t("Open sounds folder"), onclick: () => void Bridge.revealSoundsFolder() });
  const reloadSounds = h("button", {
    text: t("Reload sounds"),
    onclick: () => void Bridge.reloadSounds().then(() => window.setTimeout(countCustom, 300)),
  });

  const autoClose = h("input", {
    type: "number", min: "3", max: "120", step: "1",
    value: String(Math.round(settings.autoCloseInterval)),
    style: "width:72px",
  }) as HTMLInputElement;
  autoClose.addEventListener("change", () => {
    settings.autoCloseInterval = Math.max(3, Math.min(120, Number(autoClose.value) || 15));
    autoClose.value = String(settings.autoCloseInterval);
    void save();
  });

  // The closed island (core/closed.ts): what stays at the top of the screen.
  const closed = h("select", {}) as HTMLSelectElement;
  closed.append(
    h("option", { value: "mochi", text: t("Mochi, as on a Mac without a notch") }),
    h("option", { value: "time", text: t("The time") }),
    h("option", { value: "datetime", text: t("The date and the time") }),
    h("option", { value: "claude", text: t("Claude usage") }),
    h("option", { value: "music", text: t("What's playing") }),
    h("option", { value: "empty", text: t("Nothing, just the island") }),
    h("option", { value: "hidden", text: t("Hide the island") }),
  );
  closed.value = closedIsland(settings.closedIsland);
  closed.addEventListener("change", () => {
    settings.closedIsland = closed.value;
    void save();
  });

  const screen = h("select", {}) as HTMLSelectElement;
  screen.append(
    h("option", { value: "primary", text: t("Main display") }),
    h("option", { value: "cursor", text: t("Display under the cursor") }),
  );
  screen.value = settings.screen;
  void Bridge.listMonitors().then((list) => {
    for (const m of list ?? []) screen.append(h("option", { value: m.key, text: m.label }));
    // Set again now the option exists. A display saved under an older key (moved,
    // resized, or saved before names were kept) is shown by its place or its
    // name; one that is gone shows as the main one.
    const saved = settings.screen;
    const [place, name] = saved.split("|");
    const keys = (list ?? []).map((m) => m.key);
    screen.value =
      keys.find((k) => k === saved) ??
      (saved.startsWith("at:") ? keys.find((k) => k.split("|")[0] === place) : undefined) ??
      (name ? keys.find((k) => k.split("|")[1] === name) : undefined) ??
      saved;
    if (!screen.value) screen.value = "primary";
  });
  screen.addEventListener("change", () => {
    settings.screen = screen.value;
    void save();
  });

  const sw = (on: boolean, set: (v: boolean) => void) => toggle(on, (v) => { set(v); void save(); });
  // Kept, so a change made from the island shows here too (generalSync).
  const sound = sw(settings.soundEnabled, (v) => (settings.soundEnabled = v));
  const openOnHover = sw(settings.openOnHover, (v) => (settings.openOnHover = v));
  const autostart = sw(settings.autostart, (v) => (settings.autostart = v));
  generalSync = () => {
    setSwitch(sound, settings.soundEnabled);
    setSwitch(openOnHover, settings.openOnHover);
    setSwitch(autostart, settings.autostart);
    // A field being edited keeps what is in it; it catches up when it is left.
    if (document.activeElement !== volume) volume.value = String(settings.soundVolume);
    if (document.activeElement !== autoClose) {
      autoClose.value = String(Math.round(settings.autoCloseInterval));
    }
  };
  volume.addEventListener("blur", () => generalSync?.());
  autoClose.addEventListener("blur", () => generalSync?.());

  return {
    general: [
      card("", null,
        item(t("Language"), null, languageSelect()),
        item(t("Launch at startup"), null, autostart),
        hubCtx ? openAtLaunchItem(hubCtx) : null,
      ),
      card("", null,
        item(t("Sound"), null, volume, sound),
        // Your own sounds: for the few who make them.
        advanced(
          h("div", { class: "hint", text: t("Drop a file named like one of Mochi's sounds (finish.wav, approval.mp3, greet.m4a…) in the sounds folder to replace it, then Reload.") }),
          h("div", { class: "row" }, soundsFolder, reloadSounds, customCount),
        ),
      ),
      recapCard(),
      // Fork: tells when an official release is out, never installs one over this
      // build (update.rs FORK_BUILD), so the rows offer the GitHub page only.
      card("", null, ...updateRows(toggle, version)),
    ],
    island: card(t("Behavior"), null,
      item(t("Open on hover"), t("Hovering the island opens it; it folds again shortly after the pointer leaves. Click inside to keep it open."),
        openOnHover),
      item(t("Open for every pill’s alerts"), t("When a pill other than the one shown finishes or hits an error, the notch shows it for a moment, then the pill you had comes back."),
        sw(settings.alertsFromAllPills, (v) => (settings.alertsFromAllPills = v))),
      item(t("Clicking an agent opens its window"), t("A click on a session's pill brings its terminal or editor forward, as Open terminal does."),
        sw(settings.clickOpensWindow, (v) => (settings.clickOpensWindow = v))),
      item(t("Auto-close"), t("seconds after you leave the island"), autoClose),
      item(t("Show clock in the island"), t("The date and the time in the middle of the island when it is compact."),
        sw(settings.showClock, (v) => (settings.showClock = v))),
      item(t("Closed island shows"), t("A PC has no notch: once closed, a small island stays at the top of the screen. Hover it to bring Coucou back. Hidden, move the pointer to the very top of the screen."), closed),
      item("Keep island visible", "stays compact at the top instead of hiding",
        sw(settings.keepVisible ?? false, (v) => (settings.keepVisible = v))),
      item(t("Island lives on"), null, screen),
    ),
    mochi: card("", null,
      item("Mochi's name", "What the chat calls itself, and the name on the main Mochi's pill when nothing runs.",
        nameInput(settings.mochiName ?? "", t("Mochi"), (v) => { settings.mochiName = v; }, fork.save)),
      item("Quick screenshot", "Ctrl+drag Mochi out: skip his scan and capture 0.2 s after the drop",
        sw(settings.quickScan ?? false, (v) => (settings.quickScan = v))),
    ),
    // Dictation: the chat's mic, with the speech-to-text model below.
    voice: card("", null,
      item("Keep the mic on", "after a spoken question, listen again once the reply is in",
        sw(settings.keepMicOn ?? false, (v) => (settings.keepMicOn = v))),
    ),
  };
}

/**
 * Settings → Wardrobe: what Mochi wears. The built-in outfits and every skin (the
 * shipped ones and the user's folder), a click keeps one. The island learns of it
 * through the saved settings, like any other preference. Fork: the big previews
 * dress the Mochi picked in the fork's wardrobe section (settings/fork.ts), which
 * adds the mode, the Mochis and the body shapes around them.
 */
let wardrobeOff: (() => void) | null = null;

/**
 * Paints an icon on `canvas` so that it is whole and inside it, `margin` pixels from
 * every edge. The icon is first drawn on a canvas twice as large (a tall hat, wide
 * wings, a scarf's tail, or a body the icon code itself would cut at its own edge all
 * come out complete), then scaled down and moved only as far as needed.
 */
function paintFitted(canvas: HTMLCanvasElement, dpr: number, margin: number, paint: (ctx: CanvasRenderingContext2D) => void) {
  const ctx = canvas.getContext("2d");
  if (!ctx) return;
  const { width: W, height: H } = canvas;
  const big = document.createElement("canvas");
  big.width = W * 2;
  big.height = H * 2;
  const bctx = big.getContext("2d", { willReadFrequently: true });
  if (!bctx) return;
  // The icon's own origin lands half a canvas inside the large one, so it can overflow on every side.
  bctx.setTransform(dpr, 0, 0, dpr, W / 2, H / 2);
  paint(bctx);
  const px = bctx.getImageData(0, 0, W * 2, H * 2).data;
  let [x0, y0, x1, y1] = [W * 2, H * 2, -1, -1];
  for (let y = 0; y < H * 2; y++) {
    for (let x = 0; x < W * 2; x++) {
      if (px[(y * W * 2 + x) * 4 + 3] > 8) {
        if (x < x0) x0 = x;
        if (x > x1) x1 = x;
        if (y < y0) y0 = y;
        if (y > y1) y1 = y;
      }
    }
  }
  ctx.setTransform(1, 0, 0, 1, 0, 0);
  ctx.clearRect(0, 0, W, H);
  if (x1 < 0) return;
  // The picture's edges in the icon's own coordinates, then after shrinking about the middle.
  const [l, r, t, b] = [x0 - W / 2, x1 + 1 - W / 2, y0 - H / 2, y1 + 1 - H / 2];
  const s = Math.min(1, (W - 2 * margin) / (r - l), (H - 2 * margin) / (b - t));
  const [sl, sr] = [W / 2 + (l - W / 2) * s, W / 2 + (r - W / 2) * s];
  const [st, sb] = [H / 2 + (t - H / 2) * s, H / 2 + (b - H / 2) * s];
  const dx = sl < margin ? margin - sl : sr > W - margin ? W - margin - sr : 0;
  const dy = st < margin ? margin - st : sb > H - margin ? H - margin - sb : 0;
  ctx.setTransform(s, 0, 0, s, W / 2 - s * W + dx, H / 2 - s * H + dy);
  ctx.drawImage(big, 0, 0);
}

function outfitPreviews(look: OutfitChoice): { el: HTMLElement; refresh: () => void } {
  const ICON = 72;
  const grid = h("div", { class: "wardrobe-set" });
  const buttons = new Map<OutfitSelection, HTMLButtonElement>();

  const nameOf = (sel: OutfitSelection) => (isSkinSelection(sel) ? skinLabel(sel) : t(OUTFIT_KEYS[sel]));
  const refresh = () => {
    const current = look.outfit();
    for (const [sel, button] of buttons) button.classList.toggle("on", sel === current);
  };
  const draw = () => {
    clear(grid);
    buttons.clear();
    const season = seasonalOutfit(new Date());
    const dpr = Math.min(2, window.devicePixelRatio || 1);
    const all = [...new Set<OutfitSelection>([...OUTFIT_SELECTIONS, ...(skinSelections() as OutfitSelection[])])];
    for (const sel of all) {
      const canvas = h("canvas") as HTMLCanvasElement;
      canvas.width = canvas.height = Math.round(ICON * dpr);
      paintFitted(canvas, dpr, Math.round(3 * dpr), (ctx) => {
        drawWardrobeIcon(ctx, ICON, sel, season, WARDROBE_STRINGS.autoBadge);
      });
      const button = h("button", { class: "wardrobe-pick", title: nameOf(sel), "aria-label": nameOf(sel) },
        canvas, h("span", { text: nameOf(sel) }));
      button.addEventListener("click", () => {
        look.choose(sel);
        refresh();
      });
      buttons.set(sel, button);
      grid.append(button);
    }
    refresh();
  };

  wardrobeOff?.();
  wardrobeOff = onSkinsChange(draw);
  void loadUserSkins();
  declaredViews.push(refresh);
  draw();
  const folder = h("div", { class: "row" },
    h("label", { text: t("Your own skins") }),
    h("button", { text: t("Open skins folder"), onclick: () => void Bridge.openSkinsFolder() }),
    h("span", { class: "hint", text: t("Drop a skin file (.json) in it: it shows up here by itself.") }),
  );
  return { el: h("div", {}, grid, folder), refresh };
}

/**
 * Settings → General → Language, as on the Mac: "System" follows the
 * system's language when Coucou has it (else English), or one of the ten.
 * Both windows and the tray switch in place, without a restart.
 */
function languageSelect(): HTMLSelectElement {
  const select = h("select", {}) as HTMLSelectElement;
  select.append(h("option", { value: "", text: t("System") }));
  for (const { code, name } of LANGUAGES) select.append(h("option", { value: code, text: name, lang: code }));
  select.value = LANGUAGES.some((l) => l.code === settings.language) ? settings.language : "";
  select.addEventListener("change", () => {
    settings.language = select.value;
    void save();
    applyLanguage();
  });
  return select;
}

// ── Shortcuts section ─────────────────────────────────────────────────────────

const SHORTCUTS_UI = {
  get hint() { return t("Work from any app. Click a shortcut to change it, then press the new keys — Esc cancels, Backspace removes it."); },
  get global() { return t("From anywhere"); },
  get island() { return t("In the open island"); },
  get recording() { return t("Press keys…"); },
  get none() { return t("None"); },
  get reset() { return t("Reset to defaults"); },
  get inUse() { return t("In use by another app"); },
  get duplicate() { return t("Used twice"); },
  get invalid() { return t("Not a valid shortcut"); },
  get unavailable() { return t("Not available"); },
  types: (ch: string) => t("Types “{char}”", { char: ch }),
  typesNote: (keys: string, ch: string) =>
    t("{keys} types “{char}” on your keyboard, so it can't be a shortcut. Pick another key.", { keys, char: ch }),
  get needsModifier() { return t("Hold Ctrl, Alt or the Windows key with it."); },
  get unsupportedKey() { return t("That key can't be used in a shortcut."); },
  get wayland() {
    return t("Your Wayland desktop doesn't let apps listen for keys outside their own windows. Add the shortcuts in your system's keyboard settings instead, with these commands:");
  },
  get noDisplay() { return t("No display server was found, so global shortcuts are off."); },
  get portalPending() {
    return t("Asking your desktop to register the shortcuts. It may show its own window to confirm them.");
  },
  get portalActive() {
    return t("These shortcuts are registered with your desktop. It may ask you to confirm them or to pick other keys; when it says which keys it uses, they show next to each shortcut.");
  },
  get portalFallback() {
    return t("If one doesn't work, you can also add it in your system's keyboard settings with these commands:");
  },
  desktopKeys: (keys: string) => t("Desktop: {keys}", { keys }),
  get refused() { return t("Not set by your desktop"); },
};

function shortcutsSection(initial: ShortcutsReport | null): HTMLElement[] {
  let report = initial;
  const list = h("div", { class: "shortcut-list" });
  const feedback = h("div", {});
  const blockedNote = h("div", {});

  let stopRecording: (() => void) | null = null;

  function store(id: string, binding: Binding) {
    settings.shortcuts = { ...settings.shortcuts, [id]: binding };
    void save();
  }

  function tagFor(id: string, dups: Set<string>): HTMLElement | null {
    if (dups.has(id)) return h("span", { class: "tag err", text: SHORTCUTS_UI.duplicate });
    const st = report?.actions.find((a) => a.id === id);
    switch (st?.status) {
      case "inUse": return h("span", { class: "tag warn", text: SHORTCUTS_UI.inUse });
      case "duplicate": return h("span", { class: "tag err", text: SHORTCUTS_UI.duplicate });
      case "invalid": return h("span", { class: "tag err", text: SHORTCUTS_UI.invalid });
      case "typesCharacter": return h("span", { class: "tag warn", text: SHORTCUTS_UI.types(st.typed ?? "?") });
      case "unsupported": return h("span", { class: "tag", text: SHORTCUTS_UI.unavailable });
      case "refused": return h("span", { class: "tag warn", text: SHORTCUTS_UI.refused });
      // Wayland: the desktop may run it on other keys than the ones asked for.
      case "active": return st.trigger ? h("span", { class: "tag", text: SHORTCUTS_UI.desktopKeys(st.trigger) }) : null;
      default: return null;
    }
  }

  function record(id: string, binding: Binding, button: HTMLButtonElement) {
    stopRecording?.();
    clear(feedback);
    button.classList.add("recording");
    button.textContent = SHORTCUTS_UI.recording;
    void Bridge.shortcutsSuspend(true);

    const onKey = (e: KeyboardEvent) => {
      e.preventDefault();
      e.stopPropagation();
      const result = recordPress(e);
      switch (result.kind) {
        case "pending":
          return;
        case "keys":
          finish();
          store(id, { keys: result.keys, enabled: true });
          return;
        case "clear":
          finish();
          store(id, { keys: "", enabled: binding.enabled });
          return;
        case "typesCharacter":
          finish();
          feedback.append(h("div", {
            class: "notice warn",
            text: SHORTCUTS_UI.typesNote(displayKeys(result.keys), result.typed),
          }));
          return;
        case "needsModifier":
          feedback.replaceChildren(h("div", { class: "notice warn", text: SHORTCUTS_UI.needsModifier }));
          return;
        case "unsupported":
          feedback.replaceChildren(h("div", { class: "notice warn", text: SHORTCUTS_UI.unsupportedKey }));
          return;
        case "cancel":
          finish();
          return;
      }
    };
    const onBlur = () => finish();

    function finish() {
      window.removeEventListener("keydown", onKey, true);
      window.removeEventListener("blur", onBlur);
      stopRecording = null;
      // Takes the global shortcuts back, from what is saved by now.
      void Bridge.shortcutsSuspend(false);
      draw();
    }
    stopRecording = finish;
    window.addEventListener("keydown", onKey, true);
    window.addEventListener("blur", onBlur);
  }

  function draw() {
    clear(list);
    const dups = duplicates(activeKeys(settings.shortcuts));
    for (const d of SHORTCUTS) {
      if (!d.ported) continue;
      const binding = effective(d, settings.shortcuts);
      const keycap = h("button", {
        class: "keycap",
        text: binding.keys ? displayKeys(binding.keys) : SHORTCUTS_UI.none,
      }) as HTMLButtonElement;
      keycap.disabled = !binding.enabled;
      keycap.addEventListener("click", () => record(d.id, binding, keycap));
      const sw = toggle(binding.enabled, (on) => store(d.id, { keys: binding.keys, enabled: on }));
      const tag = binding.enabled ? tagFor(d.id, dups) : null;
      list.append(h("div", { class: binding.enabled ? "row shortcut" : "row shortcut off" },
        sw,
        h("span", { class: "shortcut-name", text: t(SHORTCUT_TEXT[d.id]) }),
        ...(tag ? [tag] : []),
        keycap,
      ));
    }

    clear(blockedNote);
    const commands = (command: string) => {
      const list = h("div", { class: "diff" });
      for (const d of SHORTCUTS) {
        if (d.ported) list.append(h("div", { class: "ctx", text: `${command} ${d.id}` }));
      }
      return list;
    };
    if (report?.portal) {
      // Wayland, through the desktop's GlobalShortcuts portal; the commands
      // stay as a way around a shortcut the desktop didn't take.
      const active = report.portal === "active";
      blockedNote.append(
        h("div", {
          class: active ? "notice ok" : "notice",
          text: active ? SHORTCUTS_UI.portalActive : SHORTCUTS_UI.portalPending,
        }),
        h("div", { class: "hint", text: SHORTCUTS_UI.portalFallback }),
        commands(report.command),
      );
    } else if (report?.blocked === "wayland") {
      blockedNote.append(h("div", { class: "notice warn", text: SHORTCUTS_UI.wayland }), commands(report.command));
    } else if (report?.blocked) {
      blockedNote.append(h("div", { class: "notice warn", text: SHORTCUTS_UI.noDisplay }));
    }
  }

  const islandList = h("div", { class: "shortcut-list" });
  for (const row of ISLAND_SHORTCUTS) {
    islandList.append(h("div", { class: "row shortcut" },
      h("span", { class: "shortcut-name", text: t(row.description) }),
      h("span", { class: "keycap static", text: row.keys }),
    ));
  }

  const reset = h("button", {
    text: SHORTCUTS_UI.reset,
    onclick: () => {
      stopRecording?.();
      settings.shortcuts = {};
      clear(feedback);
      void save();
      draw();
    },
  });

  // The events are listened to once (see main); only the section on screen redraws.
  shortcutsListener = {
    report(fresh) {
      report = fresh;
      if (!stopRecording) draw();
    },
    settingsChanged() {
      if (!stopRecording) draw();
    },
  };

  draw();
  return [
    card(SHORTCUTS_UI.global, SHORTCUTS_UI.hint, list, blockedNote, feedback, h("div", { class: "row" }, reset)),
    card(SHORTCUTS_UI.island, null, islandList),
  ];
}

/** Settings → General → Weekly recap. The prefs live with the history in Rust. */
function recapCard(): HTMLElement {
  const T = {
    label: t("Weekly recap"),
    keep: t("Keep a history of my coding sessions"),
    clear: t("Clear history"),
    cleared: t("History cleared."),
    about: t("Counts and project names only — never commands, files or prompts. Kept on this computer for 12 weeks."),
  };
  const feedback = h("span", { class: "hint" });
  const sw = toggle(true, (v) => { void Bridge.recapSetEnabled(v); });
  void Bridge.recapPrefs().then((prefs) => {
    if (!prefs) return;
    sw.classList.toggle("on", prefs.enabled);
    sw.setAttribute("aria-checked", String(prefs.enabled));
  });
  const clearBtn = h("button", {
    class: "danger",
    text: T.clear,
    onclick: async () => {
      clearBtn.disabled = true;
      await Bridge.recapClear();
      feedback.textContent = T.cleared;
      window.setTimeout(() => {
        clearBtn.disabled = false;
        feedback.textContent = "";
      }, 2400);
    },
  }) as HTMLButtonElement;
  return card(T.label, T.about,
    item(T.keep, null, sw),
    advanced(h("div", { class: "row" }, clearBtn, feedback)),
  );
}

// ── Language ──────────────────────────────────────────────────────────────────

/** The shortcuts section on screen, told about the events listened to once in main. */
let shortcutsListener: { report(fresh: ShortcutsReport): void; settingsChanged(): void } | null = null;

/**
 * Shows the language Settings asks for. A change redraws the window in place,
 * where it was scrolled to: nothing reloads, nothing is written.
 */
function applyLanguage() {
  setLanguage(resolveLanguage(settings.language, systemLanguages()));
}

function applyDirection() {
  document.documentElement.dir = isRtl() ? "rtl" : "ltr";
  document.title = "Coucou";
}

// ── Boot ──────────────────────────────────────────────────────────────────────

async function main() {
  const boot = await Bridge.boot();
  if (boot) {
    settings = { ...settings, ...boot.settings };
    version = boot.version;
  }
  setLanguage(resolveLanguage(settings.language, systemLanguages()));
  applyDirection();
  hub = await startHub(windowRoot, {
    version,
    flowPages: FLOW_PAGE_RENDERERS,
    renderNotch: async (page, container, ctx) => {
      // Opened on another page: its category. A redraw of the same page keeps the one on screen.
      if (page !== notchPage) current = CATEGORY_OF[page] ?? "general";
      // A Flow page opens Flow on its own tab.
      if (FLOW_PAGES.some((p) => p.id === page)) flowTab.id = page === "flowsettings" ? "options" : page;
      if (MAIL_PAGES.some((p) => p.id === page)) mailTab.id = page;
      notchPage = page;
      root = container;
      hubCtx = ctx;
      await ctx.refresh();
      await render();
    },
  });
  onLanguageChange(() => {
    applyDirection();
    hub?.redraw();
  });

  void onEvent<ShortcutsReport>("shortcuts-status", (fresh) => shortcutsListener?.report(fresh));
  void onEvent<UpdateStatus>("update-status", (fresh) => updatesListener?.(fresh));
  void onEvent<Settings>("settings-changed", (s) => {
    const before = `${settings.chatProvider}|${settings.ollamaUrl}|${settings.lmstudioUrl}|${settings.customUrl}`;
    settings = { ...settings, ...s };
    shortcutsListener?.settingsChanged();
    generalSync?.();
    for (const redraw of declaredViews) redraw();
    forkSettingsChanged();
    const after = `${settings.chatProvider}|${settings.ollamaUrl}|${settings.lmstudioUrl}|${settings.customUrl}`;
    if (before !== after) localRedraw?.();
    applyLanguage();
  });
}

/** The page the Coucou window asked for. */
let notchPage: PageId = "general";

/** The Coucou window's pages → the category they open in this layout. */
const CATEGORY_OF: Partial<Record<PageId, string>> = {
  room: "room", general: "general", wardrobe: "wardrobe", pills: "pills", integrations: "pills", agents: "agents", chat: "chat",
  flowsettings: "flow", voice: "voice", phone: "phone", shortcuts: "shortcuts",
  dictation: "flow", notes: "flow", insights: "flow", dictionary: "flow", snippets: "flow", styles: "flow",
  mailOverview: "mail", mailRules: "mail", mailBanned: "mail", mailVIP: "mail",
};

/** The tab on screen in Flow and in Mail; kept across redraws. "options" is Flow's settings. */
const flowTab = { id: "dictation" };
const mailTab = { id: "mailOverview" };

/** The Coucou window's own pages as tabs, the page on screen below them. */
function tabbedPages(ctx: HubContext, pages: [string, string][], tab: { id: string }): [HTMLElement, HTMLElement] {
  const tabs = h("div", { class: "flow-tabs", role: "tablist" });
  const body = h("div", { class: "flow-body" });
  const buttons = new Map<string, HTMLElement>();
  let token = 0;
  const open = async (id: string) => {
    tab.id = id;
    for (const [other, b] of buttons) b.classList.toggle("on", other === id);
    ctx.onLeave?.();
    ctx.onLeave = undefined;
    const mine = ++token;
    const page = h("div", { class: "flow-page" });
    if (id === "options") page.append(...flowCards(ctx));
    else await FLOW_PAGE_RENDERERS[id as PageId]?.(page, ctx);
    if (mine !== token) return;
    clear(body);
    body.append(page);
  };
  for (const [id, title] of pages) {
    const b = h("button", { class: "flow-tab", role: "tab", text: title, onclick: () => void open(id) });
    buttons.set(id, b);
    tabs.append(b);
  }
  void open(pages.some(([id]) => id === tab.id) ? tab.id : pages[0][0]);
  return [tabs, body];
}

/**
 * Fork: everything Flow in one category. Its pages (dictation, the Notetaker,
 * statistics, dictionary, snippets, styles) are tabs, the last one its
 * settings, under the line that says whether dictation is ready.
 */
function flowPanel(ctx: HubContext): HTMLElement[] {
  const [tabs, body] = tabbedPages(ctx, [
    ...FLOW_PAGES.filter((p) => p.id !== "flowsettings").map((p) => [p.id, p.title()] as [string, string]),
    ["options", t("Settings")],
  ], flowTab);
  return [h("div", { class: "flow-head" }, ctx.statusLine, tabs), body];
}

/** What stops the room drawn last: a redraw draws a new one. */
let roomLeave: (() => void) | undefined;

/**
 * Fork: Mochi's room as a category of its own. It gets its own context, so the
 * tabs of Flow and Mail, which hand the shared one's onLeave on, never stop it;
 * the room from the previous draw is stopped here instead.
 */
function roomPanel(ctx: HubContext): HTMLElement[] {
  roomLeave?.();
  const own = Object.create(ctx) as HubContext;
  own.onLeave = undefined;
  roomLeave = () => own.onLeave?.();
  const page = h("div", { class: "flow-page" });
  void FLOW_PAGE_RENDERERS.room?.(page, own);
  return [page];
}

/** Fork: the Mail section (Overview, Rules, Banned words, VIP) as one category. */
function mailPanel(ctx: HubContext): HTMLElement[] {
  const [tabs, body] = tabbedPages(ctx, MAIL_PAGES.map((p) => [p.id, p.title()] as [string, string]), mailTab);
  return [h("div", { class: "flow-head" }, tabs), body];
}

/** Reads what the sections of the Notch page show and draws them. */
async function render() {
  const status = (await Bridge.hooksStatus()) ?? {
    installed: false, planRelayInstalled: false, settingsPath: "", hookPath: "", hookReady: false,
  };
  const agents = await Bridge.agentHooksList();

  const hasKey = (await Bridge.secretPresent("anthropic-api-key")) ?? false;
  const claudeRelay = !hasKey && ((await Bridge.claudeReady()) ?? false);
  const shortcutReport = await Bridge.shortcutsStatus();

  const keys = [
    "stripe-api-key", "github-token", "gitlab-url", "gitlab-token", "gitea-url", "gitea-token", "vercel-token",
    "n8n-url", "n8n-api-key", "resend-api-key", "notion-api-key", "calcom-api-key",
  ];
  const present: Record<string, boolean> = {};
  for (const k of keys) present[k] = (await Bridge.secretPresent(k)) ?? false;

  // A main pill this build can run, and no pill declared twice.
  settings = { ...settings, ...sanitizeDeclared(settings) };
  const connected: Record<string, boolean> = { ...((await Bridge.agentHooksStatus()) ?? {}) };
  for (const def of availablePills()) {
    if (def.connect.kind === "key") {
      connected[def.id] = present[def.connect.key] ?? (await Bridge.keyReady(def.connect.key)) ?? false;
    }
  }
  /** A chat provider's key was saved or removed: its pill's row says so at once. */
  const keyChanged = (key: string, on: boolean) => {
    for (const def of availablePills()) {
      if (def.connect.kind === "key" && def.connect.key === key) connected[def.id] = on;
    }
    for (const redraw of declaredViews) redraw();
  };
  const chatKeys: Record<string, boolean> = {};
  for (const def of CLOUD) {
    const key = providerDef(def.id).key!;
    chatKeys[key] = (await Bridge.secretPresent(key)) ?? false;
  }
  const customKey = (await Bridge.secretPresent(CUSTOM_SERVER_KEY)) ?? false;

  declaredViews.length = 0;
  localRedraw = null;
  shortcutsListener = null;
  generalSync = null;
  const general = generalSection();
  clear(root);
  root.append(layout([
    ...(hubCtx ? [
      ["room", t("Mochi's room"), roomPanel(hubCtx)],
    ] as [string, string, HTMLElement[]][] : []),
    ["general", t("General"), general.general],
    ["island", t("Island"), [general.island]],
    ["mochi", t("Mochi"), [general.mochi]],
    ["wardrobe", t("Wardrobe"), [wardrobeSection(fork, outfitPreviews)]],
    ["pills", t("Pills"), [activePillsSection(connected), integrationsSection(present), ...whatsappSections()]],
    ["agents", t("Agents"), [claudeSection(status), agentsSection(agents), planSection(status)]],
    ["chat", t("Chat"), [subscriptionsSection(), apiSection(hasKey, claudeRelay), chatProvidersSection(chatKeys, keyChanged), localSection(customKey)]],
    ...(hubCtx ? [
      ["flow", "Flow", flowPanel(hubCtx)],
      ["voice", "OK Coucou", voiceCards(hubCtx)],
    ] as [string, string, HTMLElement[]][] : []),
    // Mail is classic Outlook's: Windows only, its pages as tabs.
    ...(hubCtx?.status.platform === "windows" ? [
      ["mail", t("Mail"), mailPanel(hubCtx)],
    ] as [string, string, HTMLElement[]][] : []),
    ["media", t("Media and voice"), [general.voice, mediaModelsSection(fork)]],
    ["phone", t("Android phone"), [phoneSection(settings.phoneLink ?? false, toggle, settings)]],
    ["shortcuts", t("Shortcuts"), shortcutsSection(shortcutReport)],
  ]));
}

// ── Layout: categories on the side, a search over every card ──────────────────

/** The category on screen; kept across redraws (a language change redraws all). */
let current = "general";

function layout(panels: [id: string, title: string, cards: HTMLElement[]][]): HTMLElement {
  const content = h("main", { class: "content" });
  const nav = h("nav", { class: "nav", "aria-label": t("Settings") });
  const empty = h("div", { class: "hint empty" });
  const search = h("input", {
    type: "search",
    class: "search",
    placeholder: t("Search settings"),
    "aria-label": t("Search settings"),
    spellcheck: "false",
    autocomplete: "off",
  }) as HTMLInputElement;

  const views = panels.map(([id, title, cards]) => {
    const panel = h("div", { class: "panel" }, h("h1", { text: title }), ...cards);
    const button = h("button", { class: "nav-item", text: title }) as HTMLButtonElement;
    button.addEventListener("click", () => {
      current = id;
      search.value = "";
      show();
      content.scrollTop = 0;
    });
    nav.append(button);
    content.append(panel);
    return { id, title, panel, button };
  });
  content.append(empty);

  // Up and down move between the categories, as in a list.
  nav.addEventListener("keydown", (e) => {
    const at = views.findIndex((v) => v.button === document.activeElement);
    if (at < 0 || (e.key !== "ArrowDown" && e.key !== "ArrowUp")) return;
    e.preventDefault();
    const next = views[(at + (e.key === "ArrowDown" ? 1 : views.length - 1)) % views.length];
    next.button.focus();
    next.button.click();
  });
  search.addEventListener("input", show);
  search.addEventListener("keydown", (e) => {
    if (e.key === "Escape" && search.value) {
      e.stopPropagation();
      search.value = "";
      show();
    }
  });

  /**
   * No query: the chosen category. A query: every card that mentions it, in
   * every category, with any folded part that mentions it opened.
   */
  function show() {
    const q = normalize(search.value);
    const has = (el: Element) => normalize(el.textContent ?? "").includes(q);
    const textOnly = (el: Element) => {
      const copy = el.cloneNode(true) as Element;
      for (const s of copy.querySelectorAll("select")) s.remove();
      return copy;
    };
    let found = false;
    for (const v of views) {
      const cards = [...v.panel.children].filter((c) => c.tagName === "SECTION") as HTMLElement[];
      if (!q) {
        v.panel.hidden = v.id !== current;
        for (const c of cards) c.hidden = false;
      } else {
        const all = normalize(v.title).includes(q) || [...v.panel.querySelectorAll(".flow-tab")].some(has);
        let hits = 0;
        for (const c of cards) {
          c.hidden = !all && !has(c);
          if (c.hidden) continue;
          hits++;
          // A list's choices don't open a fold: "mic" is not a reason to add a model.
          if (!all) for (const d of c.querySelectorAll("details")) if (has(textOnly(d))) d.open = true;
        }
        v.panel.hidden = hits === 0 && !all;
        found ||= !v.panel.hidden;
      }
      const on = !q && v.id === current;
      v.button.classList.toggle("on", on);
      if (on) v.button.setAttribute("aria-current", "page");
      else v.button.removeAttribute("aria-current");
    }
    empty.hidden = !q || found;
    empty.textContent = t("No settings match “{query}”.", { query: search.value.trim() });
  }
  show();

  return h("div", { class: "shell" },
    h("aside", { class: "side" },
      h("div", { class: "brand" }, h("span", { text: "Coucou" }), h("span", { class: "version", text: version })),
      search,
      nav,
      h("div", {
        class: "hint side-foot",
        text: t("No telemetry. Network requests only go to the services you configure yourself."),
      }),
    ),
    content,
  );
}

void main();
