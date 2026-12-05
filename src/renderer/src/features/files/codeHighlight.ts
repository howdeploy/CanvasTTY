import { toJsxRuntime } from "hast-util-to-jsx-runtime";
import { common, createLowlight } from "lowlight";
import type { ReactElement } from "react";
import { Fragment, jsx, jsxs } from "react/jsx-runtime";
import { COMMON_LANGUAGES } from "./fileLanguage.ts";
import { MAX_HIGHLIGHT_TOKENS, withinHighlightLimits } from "./textPreview.ts";
import type { HighlightLines, HighlightToken } from "./textPreview.ts";

/**
 * Deterministic code highlighting for the file viewer. This module carries no
 * JSX so it can be imported directly by node:test; the matching React wrapper
 * lives in `CodeView.tsx`.
 *
 * The lowlight instance registers the curated `common` set (not `all`) because
 * `COMMON_LANGUAGES` in `fileLanguage.ts` is constrained to that set.
 */
const lowlight = createLowlight(common);
type HighlightTree = ReturnType<typeof lowlight.highlight>;
type HighlightNode = HighlightTree | HighlightTree["children"][number];

// Invariant relied on by detection: every id `detectFileLanguage` can return is
// registered here, so a detected language is never silently unhighlighted.
const missingLanguages = COMMON_LANGUAGES.filter((language) => !lowlight.registered(language));
if (missingLanguages.length > 0) {
  throw new Error(`lowlight is missing registered languages: ${missingLanguages.join(", ")}`);
}

/** True when `language` names a non-empty language registered by lowlight. */
export function isRegisteredLanguage(language: string | null | undefined): boolean {
  if (typeof language !== "string" || language.length === 0) return false;
  return lowlight.registered(language);
}

/**
 * Highlights `content` as `language`, returning a React element, or null when
 * the language is missing or unregistered (callers fall back to plain text).
 */
export function highlightCode(
  content: string,
  language: string | null | undefined
): ReactElement | null {
  if (!isRegisteredLanguage(language)) return null;
  const tree = lowlight.highlight(language as string, content);
  return toJsxRuntime(tree, { Fragment, jsx, jsxs });
}

function splitTokens(tree: HighlightTree): HighlightLines | null {
  const lines: HighlightToken[][] = [[]];
  const pending: { node: HighlightNode; classes: readonly string[] }[] = [{ node: tree, classes: [] }];
  let tokens = 0;
  while (pending.length > 0) {
    const { node, classes } = pending.pop()!;
    if (node.type === "text") {
      const parts = node.value.split("\n");
      for (let index = 0; index < parts.length; index += 1) {
        if (index > 0) lines.push([]);
        if (parts[index].length > 0) {
          tokens += 1;
          if (tokens > MAX_HIGHLIGHT_TOKENS) return null;
          lines[lines.length - 1].push({ text: parts[index], classNames: classes });
        }
      }
    } else if (node.type === "root" || node.type === "element") {
      const own = node.type === "element" ? node.properties.className : null;
      const nextClasses = Array.isArray(own) ? [...classes, ...own.filter((value): value is string => typeof value === "string")] : classes;
      for (let index = node.children.length - 1; index >= 0; index -= 1) {
        pending.push({ node: node.children[index], classes: nextClasses });
      }
    }
  }
  return lines;
}

export function highlightCodeLines(content: string, language: string | null | undefined): HighlightLines | null {
  if (!isRegisteredLanguage(language) || !withinHighlightLimits(content)) return null;
  try {
    return splitTokens(lowlight.highlight(language as string, content));
  } catch {
    return null;
  }
}
