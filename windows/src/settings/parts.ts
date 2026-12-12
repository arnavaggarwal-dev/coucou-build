// Small pieces every settings section draws with.

import { h } from "../views/dom";

export function statusDot(ok: boolean): HTMLElement {
  return h("i", { class: "dot", style: `background:${ok ? "#22c55e" : "#f4505e"}` });
}

export function renderDiff(text: string): HTMLElement {
  const box = h("div", { class: "diff" });
  for (const line of text.split("\n")) {
    const cls = line.startsWith("+") ? "add" : line.startsWith("-") ? "del" : "ctx";
    box.append(h("div", { class: cls, text: line }));
  }
  return box;
}

// Fork: the wardrobe's mode and the media models' form (settings/fork.ts).

let uid = 0;

type Part = Node | string | null | undefined | false;

/** What most people never change, folded away under a labelled disclosure. */
export function disclosure(summary: string, ...children: Part[]): HTMLDetailsElement {
  return h("details", { class: "disclosure" },
    h("summary", { text: summary }),
    h("div", { class: "disclosure-body" }, ...children),
  );
}

/** Two to four choices side by side: native radios, so arrow keys move between them. */
export function segmented(
  label: string,
  options: [value: string, text: string][],
  onChange: (value: string) => void,
): { el: HTMLElement; set(value: string): void } {
  const name = `seg-${++uid}`;
  const inputs = options.map(([value]) => {
    const input = h("input", { type: "radio", name, value }) as HTMLInputElement;
    input.addEventListener("change", () => input.checked && onChange(value));
    return input;
  });
  const el = h("div", { class: "segmented", role: "radiogroup", "aria-label": label },
    ...options.map(([, text], i) => h("label", {}, inputs[i], h("span", { text }))),
  );
  return { el, set: (value) => inputs.forEach((i) => (i.checked = i.value === value)) };
}
