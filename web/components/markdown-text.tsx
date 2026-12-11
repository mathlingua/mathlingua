"use client";

import katex from "katex";
import type { MouseEvent, ReactNode } from "react";
import { allowMathLinguaCommands } from "./latex-renderer";
import { MathLinguaSource } from "./mathlingua-source";
import styles from "./markdown-text.module.css";

/** Props for rendering Markdown prose with inline and display LaTeX. */
interface MarkdownTextProps {
  /** Markdown source after Mathlingua quote stripping. */
  text: string;
  /** Called when rendered math references another definition. */
  onReferenceClick?: (referenceKey: string) => void;
}

/** Renders document prose Markdown with KaTeX math support. */
export function MarkdownText({ text, onReferenceClick }: MarkdownTextProps) {
  const handleClick = (event: MouseEvent<HTMLDivElement>) => {
    handleReferenceClick(event, onReferenceClick);
  };

  return (
    <div
      className={
        onReferenceClick
          ? `${styles.markdown} ${styles.markdownInteractive}`
          : styles.markdown
      }
      onClick={handleClick}
    >
      {parseBlocks(text).map((block, index) => (
        <MarkdownBlock
          block={block}
          key={`${block.kind}-${index}`}
          onReferenceClick={onReferenceClick}
        />
      ))}
    </div>
  );
}

/** Renders Markdown inline content without adding block wrappers. */
export function MarkdownInline({ text }: MarkdownTextProps) {
  return <>{parseInline(text)}</>;
}

type TableAlignment = "left" | "center" | "right" | null;

type MarkdownBlock =
  | {
      kind: "paragraph";
      text: string;
    }
  | {
      kind: "heading";
      level: number;
      text: string;
    }
  | {
      kind: "unordered_list" | "ordered_list";
      items: string[];
    }
  | {
      kind: "code";
      text: string;
      language: string | null;
    }
  | {
      kind: "math";
      latex: string;
    }
  | {
      kind: "table";
      headers: string[];
      alignments: TableAlignment[];
      rows: string[][];
    };

function MarkdownBlock({
  block,
  onReferenceClick,
}: {
  block: MarkdownBlock;
  onReferenceClick?: (referenceKey: string) => void;
}) {
  switch (block.kind) {
    case "paragraph":
      return <p>{parseInline(block.text)}</p>;
    case "heading":
      return <MarkdownHeading level={block.level} text={block.text} />;
    case "unordered_list":
      return (
        <ul>
          {block.items.map((item, index) => (
            <li key={index}>{parseInline(item)}</li>
          ))}
        </ul>
      );
    case "ordered_list":
      return (
        <ol>
          {block.items.map((item, index) => (
            <li key={index}>{parseInline(item)}</li>
          ))}
        </ol>
      );
    case "code":
      if (isMathLinguaLanguage(block.language)) {
        // `mlg` and `mlg-fragment` are both syntax-highlighted as MathLingua.
        // `mlg` blocks are whole items (and are syntax-checked by `mlg check`);
        // `mlg-fragment` blocks may be any structural, formulation, or header
        // snippet and are never checked.
        return (
          <div className={styles.markdownMlgCode}>
            <MathLinguaSource
              onReferenceClick={onReferenceClick}
              source={block.text}
            />
          </div>
        );
      }
      return (
        <pre className={styles.markdownPre}>
          <code>{decodeHtmlEntities(block.text)}</code>
        </pre>
      );
    case "math":
      return <KatexMath displayMode latex={block.latex} />;
    case "table":
      return (
        <div className={styles.markdownTableWrap}>
          <table className={styles.markdownTable}>
            <thead>
              <tr>
                {block.headers.map((cell, cellIndex) => (
                  <th
                    key={cellIndex}
                    style={tableCellStyle(block.alignments[cellIndex])}
                  >
                    {parseInline(cell)}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {block.rows.map((row, rowIndex) => (
                <tr key={rowIndex}>
                  {row.map((cell, cellIndex) => (
                    <td
                      key={cellIndex}
                      style={tableCellStyle(block.alignments[cellIndex])}
                    >
                      {parseInline(cell)}
                    </td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      );
  }
}

function tableCellStyle(
  alignment: TableAlignment,
): { textAlign: "left" | "center" | "right" } | undefined {
  return alignment ? { textAlign: alignment } : undefined;
}

function handleReferenceClick(
  event: MouseEvent<HTMLElement>,
  onReferenceClick?: (referenceKey: string) => void,
) {
  if (!onReferenceClick) {
    return;
  }

  const target =
    event.target instanceof Element
      ? event.target.closest("[data-mlg-ref]")
      : null;
  if (!target || !event.currentTarget.contains(target)) {
    return;
  }
  // MathLingua source tokens are real buttons with their own click handler.
  // Leave those to the source renderer so one click opens only one card.
  if (target instanceof HTMLButtonElement) {
    return;
  }

  const referenceKey = target.getAttribute("data-mlg-ref");
  if (!referenceKey) {
    return;
  }

  event.preventDefault();
  event.stopPropagation();
  onReferenceClick(referenceKey);
}

function MarkdownHeading({ level, text }: { level: number; text: string }) {
  switch (Math.min(Math.max(level, 1), 6)) {
    case 1:
      return <h1>{parseInline(text)}</h1>;
    case 2:
      return <h2>{parseInline(text)}</h2>;
    case 3:
      return <h3>{parseInline(text)}</h3>;
    case 4:
      return <h4>{parseInline(text)}</h4>;
    case 5:
      return <h5>{parseInline(text)}</h5>;
    default:
      return <h6>{parseInline(text)}</h6>;
  }
}

function parseBlocks(text: string): MarkdownBlock[] {
  const lines = normalizeNewlines(text).split("\n");
  const blocks: MarkdownBlock[] = [];
  let index = 0;

  while (index < lines.length) {
    if (lines[index].trim() === "") {
      index += 1;
      continue;
    }

    const trimmed = lines[index].trim();
    const heading = /^(#{1,6})\s+(.+)$/.exec(trimmed);
    if (heading) {
      blocks.push({
        kind: "heading",
        level: heading[1].length,
        text: heading[2],
      });
      index += 1;
      continue;
    }

    if (trimmed === "$$") {
      const mathLines: string[] = [];
      index += 1;
      while (index < lines.length && lines[index].trim() !== "$$") {
        mathLines.push(lines[index]);
        index += 1;
      }
      if (index < lines.length) {
        index += 1;
      }
      blocks.push({ kind: "math", latex: mathLines.join("\n").trim() });
      continue;
    }

    const codeFence = /^```([A-Za-z0-9_-]+)?\s*$/.exec(trimmed);
    if (codeFence) {
      const codeLines: string[] = [];
      const language = codeFence[1]?.toLowerCase() ?? null;
      index += 1;
      while (index < lines.length && !lines[index].trim().startsWith("```")) {
        codeLines.push(lines[index]);
        index += 1;
      }
      if (index < lines.length) {
        index += 1;
      }
      blocks.push({ kind: "code", text: codeLines.join("\n"), language });
      continue;
    }

    if (/^[-*+]\s+/.test(trimmed)) {
      const items: string[] = [];
      while (index < lines.length) {
        const item = /^[-*+]\s+(.+)$/.exec(lines[index].trim());
        if (!item) {
          break;
        }
        const itemLines = [item[1]];
        index += 1;
        while (
          index < lines.length &&
          lines[index].trim() !== "" &&
          !startsBlock(lines[index]) &&
          !startsTable(lines, index)
        ) {
          itemLines.push(lines[index].trim());
          index += 1;
        }
        items.push(itemLines.join(" "));
      }
      blocks.push({ kind: "unordered_list", items });
      continue;
    }

    if (/^\d+\.\s+/.test(trimmed)) {
      const items: string[] = [];
      while (index < lines.length) {
        const item = /^\d+\.\s+(.+)$/.exec(lines[index].trim());
        if (!item) {
          break;
        }
        const itemLines = [item[1]];
        index += 1;
        while (
          index < lines.length &&
          lines[index].trim() !== "" &&
          !startsBlock(lines[index]) &&
          !startsTable(lines, index)
        ) {
          itemLines.push(lines[index].trim());
          index += 1;
        }
        items.push(itemLines.join(" "));
      }
      blocks.push({ kind: "ordered_list", items });
      continue;
    }

    if (index + 1 < lines.length) {
      const headers = splitTableRow(lines[index]);
      const alignments = headers
        ? parseTableDelimiterRow(lines[index + 1], headers.length)
        : null;
      if (headers && alignments) {
        index += 2;
        const rows: string[][] = [];
        while (index < lines.length && lines[index].trim() !== "") {
          if (startsBlock(lines[index])) {
            break;
          }
          const cells = splitTableRow(lines[index]);
          if (!cells) {
            break;
          }
          const normalized = headers.map((_, col) => cells[col] ?? "");
          rows.push(normalized);
          index += 1;
        }
        blocks.push({ kind: "table", headers, alignments, rows });
        continue;
      }
    }

    const paragraphLines: string[] = [];
    while (index < lines.length && lines[index].trim() !== "") {
      if (
        (startsBlock(lines[index]) || startsTable(lines, index)) &&
        paragraphLines.length > 0
      ) {
        break;
      }
      paragraphLines.push(lines[index].trim());
      index += 1;
    }
    blocks.push({
      kind: "paragraph",
      text: paragraphLines.join(" "),
    });
  }

  return blocks;
}

function startsTable(lines: string[], index: number): boolean {
  if (index + 1 >= lines.length) {
    return false;
  }
  const headers = splitTableRow(lines[index]);
  return Boolean(
    headers && parseTableDelimiterRow(lines[index + 1], headers.length),
  );
}

function splitTableRow(line: string): string[] | null {
  const trimmed = line.trim();
  if (!trimmed.includes("|")) {
    return null;
  }

  const cells: string[] = [];
  let current = "";
  let inMath = false;
  let codeTicks = 0;
  let sawPipe = false;

  for (let i = 0; i < trimmed.length; i += 1) {
    const ch = trimmed[i];

    if (ch === "`") {
      let run = 1;
      while (i + run < trimmed.length && trimmed[i + run] === "`") {
        run += 1;
      }
      current += trimmed.slice(i, i + run);
      if (codeTicks === 0) {
        codeTicks = run;
      } else if (codeTicks === run) {
        codeTicks = 0;
      }
      i += run - 1;
      continue;
    }

    if (codeTicks === 0 && ch === "$" && trimmed[i - 1] !== "\\") {
      inMath = !inMath;
      current += ch;
      continue;
    }

    if (codeTicks === 0 && !inMath && ch === "\\" && trimmed[i + 1] === "|") {
      current += "|";
      i += 1;
      continue;
    }

    if (codeTicks === 0 && !inMath && ch === "|") {
      sawPipe = true;
      cells.push(current.trim());
      current = "";
      continue;
    }

    current += ch;
  }

  if (!sawPipe) {
    return null;
  }

  cells.push(current.trim());

  if (trimmed.startsWith("|") && cells.length > 0 && cells[0] === "") {
    cells.shift();
  }
  if (
    trimmed.endsWith("|") &&
    !trimmed.endsWith("\\|") &&
    cells.length > 0 &&
    cells[cells.length - 1] === ""
  ) {
    cells.pop();
  }

  return cells.length > 0 ? cells : null;
}

function parseTableDelimiterRow(
  line: string,
  expectedColumns: number,
): TableAlignment[] | null {
  const cells = splitTableRow(line);
  if (!cells || cells.length !== expectedColumns) {
    return null;
  }

  const alignments: TableAlignment[] = [];
  for (const cell of cells) {
    if (!/^:?-{1,}:?$/.test(cell)) {
      return null;
    }
    const left = cell.startsWith(":");
    const right = cell.endsWith(":");
    if (left && right) {
      alignments.push("center");
    } else if (left) {
      alignments.push("left");
    } else if (right) {
      alignments.push("right");
    } else {
      alignments.push(null);
    }
  }
  return alignments;
}

function startsBlock(line: string): boolean {
  const trimmed = line.trim();

  return (
    /^(#{1,6})\s+/.test(trimmed) ||
    trimmed === "$$" ||
    trimmed.startsWith("```") ||
    /^[-*+]\s+/.test(trimmed) ||
    /^\d+\.\s+/.test(trimmed)
  );
}

function parseInline(text: string): ReactNode[] {
  const nodes: ReactNode[] = [];
  let index = 0;

  while (index < text.length) {
    if (text[index] === "$" && text[index + 1] !== "$") {
      const end = findNext(text, "$", index + 1);
      if (end !== -1) {
        nodes.push(
          <KatexMath key={nodes.length} latex={text.slice(index + 1, end)} />,
        );
        index = end + 1;
        continue;
      }
    }

    if (text[index] === "`") {
      let tickCount = 1;
      while (
        index + tickCount < text.length &&
        text[index + tickCount] === "`"
      ) {
        tickCount += 1;
      }
      const delimiter = "`".repeat(tickCount);
      const end = text.indexOf(delimiter, index + tickCount);
      if (end !== -1) {
        let codeText = text.slice(index + tickCount, end);
        if (
          tickCount > 1 &&
          codeText.length >= 2 &&
          codeText.startsWith(" ") &&
          codeText.endsWith(" ")
        ) {
          codeText = codeText.slice(1, -1);
        }
        nodes.push(
          <code key={nodes.length}>{decodeHtmlEntities(codeText)}</code>,
        );
        index = end + tickCount;
        continue;
      }
    }

    if (text.startsWith("***", index)) {
      const tripleEnd = findClosingTripleStar(text, index + 3);
      if (tripleEnd !== -1) {
        nodes.push(
          <strong key={nodes.length}>
            <em>{parseInline(text.slice(index + 3, tripleEnd))}</em>
          </strong>,
        );
        index = tripleEnd + 3;
        continue;
      }
      // Handle asymmetrical openings like ***bold** and italic* vs ***italic* and bold**
      const firstRun = peekFirstEmphasisRun(text, index + 3);
      if (firstRun === 2) {
        const singleEnd = findClosingSingleStar(text, index + 1);
        if (singleEnd !== -1) {
          nodes.push(
            <em key={nodes.length}>
              {parseInline(text.slice(index + 1, singleEnd))}
            </em>,
          );
          index = singleEnd + 1;
          continue;
        }
      }
      const doubleEnd = findClosingDoubleStar(text, index + 2);
      if (doubleEnd !== -1) {
        nodes.push(
          <strong key={nodes.length}>
            {parseInline(text.slice(index + 2, doubleEnd))}
          </strong>,
        );
        index = doubleEnd + 2;
        continue;
      }
    }

    if (text.startsWith("**", index)) {
      const end = findClosingDoubleStar(text, index + 2);
      if (end !== -1) {
        nodes.push(
          <strong key={nodes.length}>
            {parseInline(text.slice(index + 2, end))}
          </strong>,
        );
        index = end + 2;
        continue;
      }
    }

    if (text[index] === "*") {
      const end = findClosingSingleStar(text, index + 1);
      if (end !== -1) {
        nodes.push(
          <em key={nodes.length}>{parseInline(text.slice(index + 1, end))}</em>,
        );
        index = end + 1;
        continue;
      }
    }

    if (text[index] === "[") {
      const link = parseLink(text, index);
      if (link) {
        nodes.push(
          <a
            href={link.href}
            key={nodes.length}
            rel="noreferrer"
            target="_blank"
          >
            {parseInline(link.label)}
          </a>,
        );
        index = link.end;
        continue;
      }
    }

    const next = nextSpecialIndex(text, index + 1);
    nodes.push(decodeHtmlEntities(text.slice(index, next)));
    index = next;
  }

  return nodes;
}

function KatexMath({
  displayMode = false,
  latex,
}: {
  displayMode?: boolean;
  latex: string;
}) {
  const html = katex.renderToString(latex, {
    displayMode,
    strict: "ignore",
    throwOnError: false,
    trust: allowMathLinguaCommands,
  });

  if (displayMode) {
    return (
      <div
        className={styles.markdownBlockMath}
        dangerouslySetInnerHTML={{ __html: html }}
      />
    );
  }

  return (
    <span
      className={styles.markdownInlineMath}
      dangerouslySetInnerHTML={{ __html: html }}
    />
  );
}

function isEscaped(text: string, index: number): boolean {
  let backslashes = 0;
  let i = index - 1;
  while (i >= 0 && text[i] === "\\") {
    backslashes += 1;
    i -= 1;
  }
  return backslashes % 2 === 1;
}

/**
 * If `index` starts an inline `$ ... $` math span or `` `...` `` code span,
 * returns the index immediately after its closing delimiter; otherwise returns -1.
 */
function skipProtectedInlineSpan(text: string, index: number): number {
  if (
    text[index] === "$" &&
    text[index + 1] !== "$" &&
    !isEscaped(text, index)
  ) {
    const end = findNext(text, "$", index + 1);
    if (end !== -1) {
      return end + 1;
    }
  }

  if (text[index] === "`") {
    let tickCount = 1;
    while (
      index + tickCount < text.length &&
      text[index + tickCount] === "`"
    ) {
      tickCount += 1;
    }
    const delimiter = "`".repeat(tickCount);
    const end = text.indexOf(delimiter, index + tickCount);
    if (end !== -1) {
      return end + tickCount;
    }
  }

  return -1;
}

function countAsteriskRun(text: string, index: number): number {
  let run = 0;
  while (index + run < text.length && text[index + run] === "*") {
    run += 1;
  }
  return run;
}

function peekFirstEmphasisRun(text: string, start: number): number {
  let i = start;
  while (i < text.length) {
    const skipped = skipProtectedInlineSpan(text, i);
    if (skipped !== -1) {
      i = skipped;
      continue;
    }
    if (text[i] === "\\" && i + 1 < text.length) {
      i += 2;
      continue;
    }
    if (text[i] === "*") {
      return countAsteriskRun(text, i);
    }
    i += 1;
  }
  return 0;
}

function findClosingTripleStar(text: string, start: number): number {
  let i = start;
  while (i < text.length) {
    const skipped = skipProtectedInlineSpan(text, i);
    if (skipped !== -1) {
      i = skipped;
      continue;
    }
    if (text[i] === "\\" && i + 1 < text.length) {
      i += 2;
      continue;
    }
    if (text[i] === "*") {
      const run = countAsteriskRun(text, i);
      if (run === 3) {
        return i;
      }
      i += run;
      continue;
    }
    i += 1;
  }
  return -1;
}

function findClosingDoubleStar(text: string, start: number): number {
  let i = start;
  let inItalic = false;
  let fallback = -1;

  while (i < text.length) {
    const skipped = skipProtectedInlineSpan(text, i);
    if (skipped !== -1) {
      i = skipped;
      continue;
    }
    if (text[i] === "\\" && i + 1 < text.length) {
      i += 2;
      continue;
    }
    if (text[i] === "*") {
      const run = countAsteriskRun(text, i);
      if (run === 1) {
        inItalic = !inItalic;
        i += 1;
        continue;
      }
      if (run === 2) {
        if (!inItalic) {
          return i;
        }
        if (fallback === -1) {
          fallback = i;
        }
        i += 2;
        continue;
      }
      if (run === 3) {
        // Inside **bold *and italic***, the first * closes italic and the last ** closes bold;
        // inside *italic **bold***, the first ** closes bold and the last * closes outer italic.
        return inItalic ? i + 1 : i;
      }
      i += run;
      continue;
    }
    i += 1;
  }

  return fallback;
}

function findClosingSingleStar(text: string, start: number): number {
  let i = start;
  let inBold = false;
  let fallback = -1;

  while (i < text.length) {
    const skipped = skipProtectedInlineSpan(text, i);
    if (skipped !== -1) {
      i = skipped;
      continue;
    }
    if (text[i] === "\\" && i + 1 < text.length) {
      i += 2;
      continue;
    }
    if (text[i] === "*") {
      const run = countAsteriskRun(text, i);
      if (run === 1) {
        if (!inBold) {
          return i;
        }
        if (fallback === -1) {
          fallback = i;
        }
        i += 1;
        continue;
      }
      if (run === 2) {
        inBold = !inBold;
        i += 2;
        continue;
      }
      if (run === 3) {
        if (inBold) {
          // First ** closes nested bold; third * closes this outer italic span
          return i + 2;
        }
        i += 3;
        continue;
      }
      i += run;
      continue;
    }
    i += 1;
  }

  return fallback;
}

function parseLink(
  text: string,
  start: number,
): { label: string; href: string; end: number } | null {
  let labelEnd = -1;
  let i = start + 1;
  while (i < text.length) {
    const skipped = skipProtectedInlineSpan(text, i);
    if (skipped !== -1) {
      i = skipped;
      continue;
    }
    if (text[i] === "]") {
      labelEnd = i;
      break;
    }
    i += 1;
  }
  if (labelEnd === -1 || text[labelEnd + 1] !== "(") {
    return null;
  }

  const hrefEnd = text.indexOf(")", labelEnd + 2);
  if (hrefEnd === -1) {
    return null;
  }

  const href = text.slice(labelEnd + 2, hrefEnd).trim();
  if (!isSafeHref(href)) {
    return null;
  }

  return {
    label: text.slice(start + 1, labelEnd),
    href,
    end: hrefEnd + 1,
  };
}

function isSafeHref(href: string): boolean {
  return /^(https?:|mailto:)/i.test(href);
}

function nextSpecialIndex(text: string, start: number): number {
  let next = text.length;
  for (const token of ["$", "`", "*", "["]) {
    const index = text.indexOf(token, start);
    if (index !== -1 && index < next) {
      next = index;
    }
  }

  return next;
}

function findNext(text: string, token: string, start: number): number {
  let index = start;

  while (index < text.length) {
    index = text.indexOf(token, index);
    if (index === -1) {
      return -1;
    }

    if (!isEscaped(text, index)) {
      return index;
    }

    index += token.length;
  }

  return -1;
}

function isMathLinguaLanguage(language: string | null): boolean {
  return (
    language === "mlg" ||
    language === "mlg-fragment" ||
    language === "mathlingua"
  );
}

function normalizeNewlines(text: string): string {
  return text.replace(/\r\n?/g, "\n");
}

const NAMED_ENTITIES: Record<string, string> = {
  lt: "<",
  gt: ">",
  amp: "&",
  quot: '"',
  apos: "'",
  tilde: "~",
  nbsp: "\u00A0",
  cent: "¢",
  pound: "£",
  yen: "¥",
  euro: "€",
  copy: "©",
  reg: "®",
  sect: "§",
  deg: "°",
  plusmn: "±",
  times: "×",
  divide: "÷",
  micro: "µ",
  para: "¶",
  middot: "·",
  ndash: "–",
  mdash: "—",
  lsquo: "‘",
  rsquo: "’",
  sbquo: "‚",
  ldquo: "“",
  rdquo: "”",
  bdquo: "„",
  dagger: "†",
  Dagger: "‡",
  bull: "•",
  hellip: "…",
  permil: "‰",
  prime: "′",
  Prime: "″",
  larr: "←",
  uarr: "↑",
  rarr: "→",
  darr: "↓",
  harr: "↔",
  forall: "∀",
  part: "∂",
  exist: "∃",
  empty: "∅",
  nabla: "∇",
  isin: "∈",
  notin: "∉",
  ni: "∋",
  prod: "∏",
  sum: "∑",
  minus: "−",
  radic: "√",
  prop: "∝",
  infin: "∞",
  ang: "∠",
  and: "∧",
  or: "∨",
  cap: "∩",
  cup: "∪",
  int: "∫",
  there4: "∴",
  sim: "∼",
  cong: "≅",
  asymp: "≈",
  ne: "≠",
  equiv: "≡",
  le: "≤",
  ge: "≥",
  sub: "⊂",
  sup: "⊃",
  nsub: "⊄",
  sube: "⊆",
  supe: "⊇",
  oplus: "⊕",
  otimes: "⊗",
  perp: "⊥",
  sdot: "⋅",
};

/**
 * Decodes HTML character entities and numeric escape codes, including
 * decimal entities with or without `#` (e.g. `&#126;` and `&126;`),
 * hexadecimal entities (e.g. `&#x7e;` and `&x7E;`), and named entities.
 */
export function decodeHtmlEntities(text: string): string {
  return text.replace(
    /&(?:#([0-9]+)|#x([0-9a-fA-F]+)|([0-9]+)|x([0-9a-fA-F]+)|([a-zA-Z]+));/g,
    (match, decWithHash, hexWithHash, decNoHash, hexNoHash, named) => {
      const decStr = decWithHash ?? decNoHash;
      if (decStr !== undefined) {
        const code = parseInt(decStr, 10);
        if (!isNaN(code) && code > 0 && code <= 0x10ffff) {
          try {
            return String.fromCodePoint(code);
          } catch {
            return match;
          }
        }
        return match;
      }
      const hexStr = hexWithHash ?? hexNoHash;
      if (hexStr !== undefined) {
        const code = parseInt(hexStr, 16);
        if (!isNaN(code) && code > 0 && code <= 0x10ffff) {
          try {
            return String.fromCodePoint(code);
          } catch {
            return match;
          }
        }
        return match;
      }
      if (named !== undefined) {
        return NAMED_ENTITIES[named] ?? match;
      }
      return match;
    },
  );
}
