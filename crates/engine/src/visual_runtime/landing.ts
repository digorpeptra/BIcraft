// BIcraft's visual runtime (docs/dev/community-visuals.md "Runtime"): the landing page a visual shows
// while the host gives it no column (the visual declares `supportsLandingPage` and
// `supportsEmptyDataView`, so the host updates it without data), and short messages.
"use strict";

import { joinNames, word } from "./strings";

/**
 * The landing page's text. A host gives no column when the visual has no field, and also while its question runs or once it
 * failed (seen in Power BI Desktop 2.161.851.0): the text is true of each, and asks for no field that may be there.
 */
export function noDataText(locale: string | undefined | null, roleNames: string[]): string {
    return word(locale, "No data yet. This visual is drawn from fields in {0}.", joinNames(locale, roleNames));
}

/** What a visual with some of its fields says of those it lacks, in the locale's language. */
export function landingText(locale: string | undefined | null, roleNames: string[]): string {
    return word(locale, "Add fields to {0} to draw this visual.", joinNames(locale, roleNames));
}

/** Replaces the content of `root` with a landing page: a title and a line of text. */
export function showLanding(root: HTMLElement, title: string, text: string): void {
    clear(root);
    const box = document.createElement("div");
    box.className = "bicraft-landing";
    const h = document.createElement("p");
    h.className = "bicraft-landing-title";
    h.textContent = title;
    const p = document.createElement("p");
    p.className = "bicraft-landing-text";
    p.textContent = text;
    box.appendChild(h);
    box.appendChild(p);
    root.appendChild(box);
}

/** Replaces the content of `root` with one line of text. */
export function showMessage(root: HTMLElement, text: string): void {
    clear(root);
    const p = document.createElement("p");
    p.className = "bicraft-message";
    p.textContent = text;
    root.appendChild(p);
}

export function clear(root: Element): void {
    while (root.firstChild) {
        root.removeChild(root.firstChild);
    }
}
