"use client";

import { useState, type ReactNode } from "react";
import { ArgumentList, InlineReferenceDisplay } from "./argument-list";
import type { GroupView, SectionView } from "../lib/types";
import { LatexRenderer } from "./latex-renderer";
import { MathLinguaSource } from "./mathlingua-source";
import { MathLinguaInline } from "./mathlingua-inline";
import { MarkdownInline, MarkdownText } from "./markdown-text";
import { TypeAnnotations } from "./type-annotations";
import styles from "./group-card.module.css";
import sectionStyles from "./section-content.module.css";

/** Props for rendering one top-level MathLingua group card. */
interface GroupCardProps {
  /** Stable DOM id used for linking directly to the group. */
  anchorId: string;
  /** Serialized group data emitted by the Rust view builder. */
  group: GroupView;
  /** Called when rendered math references another definition. */
  onReferenceClick?: (referenceKey: string) => void;
  /** Optional close action shown for inline definition cards. */
  onClose?: () => void;
  /** Whether this card is rendered as an inline preview (enables top description and bottom proof toggles). */
  isPreview?: boolean;
  /** Whether resolved expression types are visible. */
  showTypes?: boolean;
  /** Optional definition trail or child cards rendered below the card face. */
  children?: ReactNode;
}

/**
 * Renders one MathLingua group and hides optional support sections until the
 * reader asks for them.
 */
export function GroupCard({
  anchorId,
  group,
  onReferenceClick,
  onClose,
  isPreview = false,
  showTypes = false,
  children,
}: GroupCardProps) {
  const [showSupportSections, setShowSupportSections] = useState(false);
  const [showSource, setShowSource] = useState(false);
  const [showDescription, setShowDescription] = useState(false);
  const [showProof, setShowProof] = useState(false);
  const [showProofSource, setShowProofSource] = useState(false);
  const headingTooltip = group.heading ?? undefined;
  const headingParts = group.heading_latex
    ? (() => {
        const split = splitHeadingLatex(group.heading_latex);
        return {
          called: capitalizeLeadingRenderedLatexWord(split.called),
          written: split.written,
        };
      })()
    : null;
  const resourceCard = buildResourceCard(group);
  const parameterDestructurings = group.parameter_destructurings ?? [];
  const hasHeading = resourceCard !== null || headingParts !== null;
  const bodyText = group.body_text?.trim() ? group.body_text : null;
  const descriptionText = group.description_text?.trim()
    ? group.description_text
    : null;
  const proofText = group.proof_text?.trim() ? group.proof_text : null;
  const proofSource = group.proof_source?.trim() ? group.proof_source : null;
  const hasSupportSections =
    group.sections.some(
      (section) =>
        isSupportSection(group.kind, section) &&
        !isCardBodySection(group.kind, section),
    ) || resourceCardHasHiddenFields(resourceCard);
  const frontFaceClass = `${styles.cardFace} ${styles.cardFront}${
    onClose ? ` ${styles.cardFaceClosable}` : ""
  }${showSource ? ` ${styles.cardFaceInactive}` : ""}`;
  const backFaceClass = `${styles.cardFace} ${styles.cardBack}${
    onClose ? ` ${styles.cardFaceClosable}` : ""
  }${showSource ? "" : ` ${styles.cardFaceInactive}`}`;
  const visibleSections = showSupportSections
    ? group.sections.filter(
        (section) => !isCardBodySection(group.kind, section),
      )
    : group.sections.filter(
        (section) =>
          !isSupportSection(group.kind, section) &&
          !isCardBodySection(group.kind, section),
      );
  const hasVisibleSections = visibleSections.length > 0;

  const handleShowSource = () => {
    setShowSource(true);
  };

  const handleShowRendered = () => {
    setShowSource(false);
  };

  const flipperClass = showSource
    ? `${styles.cardFlipper} ${styles.cardFlipperFlipped}`
    : styles.cardFlipper;

  return (
    <section className={styles.card} id={anchorId}>
      {isPreview && descriptionText ? (
        <div className={styles.previewDescription}>
          <button
            aria-expanded={showDescription}
            aria-label={
              showDescription ? "Hide description" : "Show description"
            }
            className={styles.previewAccordionToggle}
            onClick={() => setShowDescription((value) => !value)}
            title={showDescription ? "Hide description" : "Show description"}
            type="button"
          >
            <span
              aria-hidden="true"
              className={styles.previewDescriptionChevron}
            />
          </button>
          {showDescription ? (
            <div className={styles.previewDescriptionBody}>
              <MarkdownText
                onReferenceClick={onReferenceClick}
                text={descriptionText}
              />
            </div>
          ) : null}
        </div>
      ) : null}
      <div
        className={
          showSource
            ? `${styles.cardStage} ${styles.cardStageFlipped}`
            : styles.cardStage
        }
      >
        <div className={flipperClass}>
          <article aria-hidden={showSource} className={frontFaceClass}>
            <button
              aria-label="Show MathLingua source"
              className={`${styles.iconToggle} ${styles.sourceToggle}`}
              onClick={handleShowSource}
              tabIndex={showSource ? -1 : 0}
              title="Show MathLingua source"
              type="button"
            >
              <CodeIcon />
            </button>
            {onClose ? (
              <button
                aria-label="Close definition"
                className={`${styles.iconToggle} ${styles.closeToggle}`}
                onClick={onClose}
                tabIndex={showSource ? -1 : 0}
                title="Close definition"
                type="button"
              >
                <CloseIcon />
              </button>
            ) : null}
            {hasHeading ? (
              <header className={styles.header}>
                <h3
                  className={
                    resourceCard
                      ? `${styles.heading} ${styles.resourceHeading}`
                      : headingParts?.written
                        ? `${styles.heading} ${styles.headingLatex} ${styles.headingSplit}`
                        : `${styles.heading} ${styles.headingLatex}`
                  }
                  title={resourceCard?.href ?? headingTooltip}
                >
                  {resourceCard ? (
                    resourceCard.href ? (
                      <a
                        className={styles.resourceTitleLink}
                        href={resourceCard.href}
                        rel="noreferrer"
                        target="_blank"
                      >
                        <MarkdownInline text={resourceCard.title} />
                        <ExternalLinkIcon />
                      </a>
                    ) : (
                      <MarkdownInline text={resourceCard.title} />
                    )
                  ) : headingParts ? (
                    headingParts.written ? (
                      <>
                        <span className={styles.headingCalled}>
                          <LatexRenderer
                            latex={headingParts.called}
                            onReferenceClick={onReferenceClick}
                            wrap
                          />
                        </span>
                        <span className={styles.headingWritten}>
                          <LatexRenderer
                            latex={headingParts.written}
                            onReferenceClick={onReferenceClick}
                            wrap
                          />
                        </span>
                      </>
                    ) : (
                      <LatexRenderer
                        latex={headingParts.called}
                        onReferenceClick={onReferenceClick}
                        wrap
                      />
                    )
                  ) : null}
                </h3>
                {group.has_unverified_justifications ? (
                  <span
                    className={styles.unverifiedBadge}
                    title="Contains unverified justification steps — expand Appendix to inspect"
                  >
                    Unverified
                  </span>
                ) : null}
                {parameterDestructurings.length > 0 ? (
                  <div className={styles.parameterDestructurings}>
                    {parameterDestructurings.map((latex, index) => (
                      <span
                        className={styles.parameterDestructuring}
                        key={index}
                      >
                        <LatexRenderer
                          latex={latex}
                          onReferenceClick={onReferenceClick}
                        />
                      </span>
                    ))}
                  </div>
                ) : null}
              </header>
            ) : null}
            {bodyText ? (
              <div className={styles.bodyText}>
                <MarkdownText
                  onReferenceClick={onReferenceClick}
                  text={bodyText}
                />
              </div>
            ) : null}
            {resourceCard ? (
              <ResourceCardDetails
                card={resourceCard}
                onReferenceClick={onReferenceClick}
                showHiddenFields={showSupportSections}
              />
            ) : null}
            {hasVisibleSections ? (
              <div
                className={
                  hasHeading || bodyText || resourceCard
                    ? styles.sectionStack
                    : `${styles.sectionStack} ${styles.sectionStackFlush}`
                }
              >
                {visibleSections.map((section, index) => (
                  <section
                    className={styles.sectionBlock}
                    key={`${section.label}-${index}`}
                  >
                    <div className={sectionStyles.sectionLabelRow}>
                      <span className={sectionStyles.sectionLabel}>
                        {section.label}
                      </span>
                      {section.inline_reference ? (
                        <span className={sectionStyles.inlineArgument}>
                          <InlineReferenceDisplay
                            href={section.inline_reference.href ?? null}
                            onReferenceClick={onReferenceClick}
                            referenceKey={section.inline_reference.reference_key}
                            source={section.inline_reference.source}
                            text={section.inline_reference.text}
                          />
                        </span>
                      ) : section.inline_argument ? (
                        section.inline_latex ? (
                          <span
                            className={`${sectionStyles.inlineArgument} ${sectionStyles.inlineArgumentLatex}`}
                          >
                            <LatexRenderer
                              latex={section.inline_latex}
                              onReferenceClick={onReferenceClick}
                            />
                          </span>
                        ) : (
                          <MathLinguaInline
                            className={sectionStyles.inlineArgument}
                            text={section.inline_argument}
                          />
                        )
                      ) : null}
                    </div>
                    {showTypes &&
                    (section.inline_type_info?.length ?? 0) > 0 ? (
                      <TypeAnnotations
                        entries={section.inline_type_info ?? []}
                      />
                    ) : null}
                    {section.arguments.length > 0 ? (
                      <ArgumentList
                        arguments={section.arguments}
                        onReferenceClick={onReferenceClick}
                        showTypes={showTypes}
                      />
                    ) : null}
                  </section>
                ))}
              </div>
            ) : null}
            {hasSupportSections ? (
              <button
                aria-expanded={showSupportSections}
                aria-label={
                  showSupportSections
                    ? "Hide supporting sections"
                    : "Show supporting sections"
                }
                className={styles.documentedToggle}
                onClick={() => setShowSupportSections((value) => !value)}
                tabIndex={showSource ? -1 : 0}
                title={
                  showSupportSections
                    ? "Hide supporting sections"
                    : "Show supporting sections"
                }
                type="button"
              >
                <span
                  className={styles.documentedToggleChevron}
                  aria-hidden="true"
                />
              </button>
            ) : null}
          </article>
          <article aria-hidden={!showSource} className={backFaceClass}>
            <button
              aria-label="Show rendered entry"
              className={`${styles.iconToggle} ${styles.sourceToggle}`}
              onClick={handleShowRendered}
              tabIndex={showSource ? 0 : -1}
              title="Show rendered entry"
              type="button"
            >
              <CardIcon />
            </button>
            {onClose ? (
              <button
                aria-label="Close definition"
                className={`${styles.iconToggle} ${styles.closeToggle}`}
                onClick={onClose}
                tabIndex={showSource ? 0 : -1}
                title="Close definition"
                type="button"
              >
                <CloseIcon />
              </button>
            ) : null}
            <MathLinguaSource
              onReferenceClick={onReferenceClick}
              source={group.source}
            />
          </article>
        </div>
      </div>
      {children}
      {proofText ? (
        isPreview ? (
          <div className={styles.proofAccordion}>
            <button
              aria-expanded={showProof}
              aria-label={showProof ? "Hide proof" : "Show proof"}
              className={styles.previewAccordionToggle}
              onClick={() => setShowProof((value) => !value)}
              title={showProof ? "Hide proof" : "Show proof"}
              type="button"
            >
              <span
                aria-hidden="true"
                className={styles.proofAccordionChevron}
              />
            </button>
            {showProof ? (
              <article className={styles.proofAccordionBody}>
                <header className={styles.proofHeader}>
                  <h4 className={styles.proofHeading}>Proof</h4>
                  {proofSource ? (
                    <button
                      aria-label={
                        showProofSource
                          ? "Show rendered proof"
                          : "Show proof MathLingua source"
                      }
                      aria-pressed={showProofSource}
                      className={`${styles.iconToggle} ${styles.proofSourceToggle}`}
                      onClick={() => setShowProofSource((value) => !value)}
                      title={
                        showProofSource
                          ? "Show rendered proof"
                          : "Show proof MathLingua source"
                      }
                      type="button"
                    >
                      {showProofSource ? <CardIcon /> : <CodeIcon />}
                    </button>
                  ) : null}
                </header>
                {showProofSource && proofSource ? (
                  <div className={styles.proofSource}>
                    <MathLinguaSource
                      onReferenceClick={onReferenceClick}
                      source={proofSource}
                    />
                  </div>
                ) : (
                  <div className={styles.proofContent}>
                    <div className={styles.proofBody}>
                      <MarkdownText
                        onReferenceClick={onReferenceClick}
                        text={proofText}
                      />
                    </div>
                    <span aria-label="End of proof" className={styles.proofEnd}>
                      <LatexRenderer latex={"\\Box"} />
                    </span>
                  </div>
                )}
              </article>
            ) : null}
          </div>
        ) : (
          <article className={styles.proof}>
            <header className={styles.proofHeader}>
              <h4 className={styles.proofHeading}>Proof</h4>
              {proofSource ? (
                <button
                  aria-label={
                    showProofSource
                      ? "Show rendered proof"
                      : "Show proof MathLingua source"
                  }
                  aria-pressed={showProofSource}
                  className={`${styles.iconToggle} ${styles.proofSourceToggle}`}
                  onClick={() => setShowProofSource((value) => !value)}
                  title={
                    showProofSource
                      ? "Show rendered proof"
                      : "Show proof MathLingua source"
                  }
                  type="button"
                >
                  {showProofSource ? <CardIcon /> : <CodeIcon />}
                </button>
              ) : null}
            </header>
            {showProofSource && proofSource ? (
              <div className={styles.proofSource}>
                <MathLinguaSource
                  onReferenceClick={onReferenceClick}
                  source={proofSource}
                />
              </div>
            ) : (
              <div className={styles.proofContent}>
                <div className={styles.proofBody}>
                  <MarkdownText
                    onReferenceClick={onReferenceClick}
                    text={proofText}
                  />
                </div>
                <span aria-label="End of proof" className={styles.proofEnd}>
                  <LatexRenderer latex={"\\Box"} />
                </span>
              </div>
            )}
          </article>
        )
      ) : null}
    </section>
  );
}

function ExternalLinkIcon() {
  return (
    <svg
      aria-hidden="true"
      className={styles.externalLinkIcon}
      focusable="false"
      viewBox="0 0 24 24"
    >
      <path d="M14 5h5v5" />
      <path d="M10 14 19 5" />
      <path d="M19 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h4" />
    </svg>
  );
}

function CloseIcon() {
  return (
    <svg
      aria-hidden="true"
      className={styles.sourceToggleIcon}
      focusable="false"
      viewBox="0 0 24 24"
    >
      <path d="M6 6l12 12" />
      <path d="M18 6 6 18" />
    </svg>
  );
}

function CodeIcon() {
  return (
    <svg
      aria-hidden="true"
      className={styles.sourceToggleIcon}
      focusable="false"
      viewBox="0 0 24 24"
    >
      <path d="m9 8-4 4 4 4" />
      <path d="m15 8 4 4-4 4" />
      <path d="m13 5-2 14" />
    </svg>
  );
}

function CardIcon() {
  return (
    <svg
      aria-hidden="true"
      className={styles.sourceToggleIcon}
      focusable="false"
      viewBox="0 0 24 24"
    >
      <path d="M5 6h14v12H5z" />
      <path d="M8 10h8" />
      <path d="M8 14h5" />
    </svg>
  );
}

/** Returns true for support sections hidden behind the card expander. */
function isSupportSection(_groupKind: string, section: SectionView): boolean {
  return (
    section.label === "Appendix" ||
    section.label === "Provides" ||
    section.label === "Id"
  );
}

/** Sections rendered as first-class card title/body content. */
function isCardBodySection(groupKind: string, section: SectionView): boolean {
  return (
    (groupKind === "Person" &&
      (section.label === "Person" || section.label === "biography")) ||
    (groupKind === "Resource" && section.label === "Resource")
  );
}

interface ResourceCardData {
  title: string;
  href: string | null;
  fields: ResourceField[];
}

interface ResourceFieldValue {
  text: string;
  referenceKey: string | null;
  source?: string;
}

interface ResourceField {
  label: string;
  values: ResourceFieldValue[];
  kind: "inline" | "link" | "description";
  hidden: boolean;
}

function ResourceCardDetails({
  card,
  onReferenceClick,
  showHiddenFields,
}: {
  card: ResourceCardData;
  onReferenceClick?: (referenceKey: string) => void;
  showHiddenFields: boolean;
}) {
  const descriptionFields = card.fields.filter(
    (field) => field.kind === "description",
  );
  const metadataFields = card.fields.filter(
    (field) =>
      field.kind !== "description" && (!field.hidden || showHiddenFields),
  );

  if (descriptionFields.length === 0 && metadataFields.length === 0) {
    return null;
  }

  return (
    <div className={styles.resourceBody}>
      {metadataFields.length > 0 ? (
        <dl className={styles.resourceMeta}>
          {metadataFields.map((field) => (
            <div className={styles.resourceMetaRow} key={field.label}>
              <dt className={styles.resourceMetaLabel}>{field.label}</dt>
              <dd className={styles.resourceMetaValue}>
                {field.values.map((value, index) => (
                  <span className={styles.resourceMetaItem} key={index}>
                    {value.referenceKey && onReferenceClick ? (
                      <button
                        className={styles.resourceMetaButton}
                        data-mlg-ref={value.referenceKey}
                        onClick={() => onReferenceClick(value.referenceKey!)}
                        title={value.source ?? value.text}
                        type="button"
                      >
                        <MarkdownInline text={value.text} />
                      </button>
                    ) : field.kind === "link" &&
                      isSafeResourceHref(value.text) ? (
                      <a
                        className={styles.resourceDataLink}
                        href={value.text}
                        rel="noreferrer"
                        target="_blank"
                      >
                        {value.text}
                      </a>
                    ) : (
                      <MarkdownInline text={value.text} />
                    )}
                  </span>
                ))}
              </dd>
            </div>
          ))}
        </dl>
      ) : null}
      {descriptionFields.map((field) => (
        <div className={styles.resourceDescription} key={field.label}>
          {field.values.map((value, index) => (
            <MarkdownText
              key={index}
              onReferenceClick={onReferenceClick}
              text={value.text}
            />
          ))}
        </div>
      ))}
    </div>
  );
}

function buildResourceCard(group: GroupView): ResourceCardData | null {
  if (group.kind !== "Resource") {
    return null;
  }

  const resourceSection = group.sections.find(
    (section) => section.label === "Resource",
  );

  if (!resourceSection) {
    return null;
  }

  const rawFields = new Map<string, ResourceFieldValue[]>();

  for (const argument of resourceSection.arguments) {
    if (argument.kind !== "group") {
      continue;
    }

    for (const section of argument.sections) {
      const values = sectionFieldValues(section);

      if (values.length === 0) {
        continue;
      }

      rawFields.set(section.label, [
        ...(rawFields.get(section.label) ?? []),
        ...values,
      ]);
    }
  }

  const title =
    rawFields.get("title")?.[0]?.text ??
    readableResourceHeading(group.heading) ??
    "Resource";
  const href =
    rawFields
      .get("url")
      ?.map((v) => v.text)
      .find(isSafeResourceHref) ?? null;
  const fields: ResourceField[] = [];

  for (const label of RESOURCE_FIELD_ORDER) {
    if (label === "title") {
      continue;
    }

    const values = rawFields.get(label);

    if (!values || values.length === 0) {
      continue;
    }

    fields.push({
      hidden: label === "url",
      label: resourceFieldLabel(label),
      values,
      kind:
        label === "description"
          ? "description"
          : label === "url" || label === "homepage"
            ? "link"
            : "inline",
    });
  }

  for (const [label, values] of rawFields) {
    if (label === "title" || RESOURCE_FIELD_ORDER.includes(label)) {
      continue;
    }

    fields.push({
      hidden: false,
      label: resourceFieldLabel(label),
      values,
      kind: "inline",
    });
  }

  return { fields, href, title };
}

function resourceCardHasHiddenFields(card: ResourceCardData | null): boolean {
  return card?.fields.some((field) => field.hidden) ?? false;
}

const RESOURCE_FIELD_ORDER = [
  "title",
  "author",
  "editor",
  "type",
  "journal",
  "publisher",
  "institution",
  "edition",
  "volume",
  "month",
  "year",
  "offset",
  "url",
  "homepage",
  "description",
];

function sectionFieldValues(section: SectionView): ResourceFieldValue[] {
  const values: ResourceFieldValue[] = [];

  if (section.inline_reference) {
    values.push({
      text: section.inline_reference.text,
      referenceKey: section.inline_reference.reference_key ?? null,
      source: section.inline_reference.source,
    });
  } else if (section.inline_argument) {
    values.push({
      text: stripQuotedText(section.inline_argument),
      referenceKey: null,
    });
  }

  for (const argument of section.arguments) {
    if (argument.kind === "reference") {
      values.push({
        text: argument.text,
        referenceKey: argument.reference_key ?? null,
        source: argument.source,
      });
    } else if (argument.kind === "text" || argument.kind === "formulation") {
      values.push({
        text: argument.text,
        referenceKey: null,
      });
    }
  }

  return values
    .map((value) => ({ ...value, text: value.text.trim() }))
    .filter((value) => value.text.length > 0);
}

function stripQuotedText(text: string): string {
  const trimmed = text.trim();

  if (trimmed.startsWith('"') && trimmed.endsWith('"') && trimmed.length >= 2) {
    return trimmed.slice(1, -1);
  }

  return trimmed;
}

function readableResourceHeading(heading: string | null): string | null {
  if (!heading?.startsWith("$")) {
    return null;
  }

  const words = heading
    .slice(1)
    .split(".")
    .filter(Boolean)
    .map((word) => word.replace(/_/g, " "));

  if (words.length === 0) {
    return null;
  }

  return words.map(capitalizeWord).join(" ");
}

function capitalizeWord(word: string): string {
  return word.replace(/[A-Za-z]/, (letter) => letter.toUpperCase());
}

function resourceFieldLabel(label: string): string {
  if (label === "url") {
    return "URL";
  }

  return label
    .replace(/_/g, " ")
    .replace(/[A-Za-z]/, (letter) => letter.toUpperCase());
}

function isSafeResourceHref(href: string): boolean {
  return /^https?:\/\//i.test(href);
}

const TITLE_WRITTEN_MARKER = "\\quad\\htmlClass{mlg-title-written}{";

/**
 * Splits a backend-joined two-part card title
 * (`<called>\quad\htmlClass{mlg-title-written}{<written>}`) into separate
 * left (`called`) and right (`written`) LaTeX fragments so each half can wrap
 * and align independently inside the card header.
 */
function splitHeadingLatex(latex: string): {
  called: string;
  written: string | null;
} {
  const markerIndex = latex.indexOf(TITLE_WRITTEN_MARKER);
  if (markerIndex < 0) {
    return { called: latex, written: null };
  }

  const contentStart = markerIndex + TITLE_WRITTEN_MARKER.length;
  let depth = 1;
  let index = contentStart;

  for (; index < latex.length; index += 1) {
    const char = latex[index];
    if (char === "\\") {
      index += 1;
      continue;
    }
    if (char === "{") {
      depth += 1;
    } else if (char === "}") {
      depth -= 1;
      if (depth === 0) {
        break;
      }
    }
  }

  if (depth !== 0) {
    return { called: latex, written: null };
  }

  if (latex.slice(index + 1).trim().length > 0) {
    return { called: latex, written: null };
  }

  const called = latex.slice(0, markerIndex).trim();
  const written = latex.slice(contentStart, index).trim();
  if (!called || !written) {
    return { called: latex, written: null };
  }

  return { called, written };
}

/**
 * Capitalizes a heading that starts with rendered text-mode LaTeX.
 *
 * The backend preserves documented `called:` capitalization, while card
 * headings read better when an all-prose title starts uppercase. Mixed
 * math/prose titles should keep their original prose casing.
 */
function capitalizeLeadingRenderedLatexWord(latex: string): string {
  let index = 0;

  while (index < latex.length && /\s/.test(latex[index])) {
    index += 1;
  }

  const textCommand = latexTextCommandAt(latex, index);

  if (!textCommand) {
    return latex;
  }

  const scan = scanLatexTextGroup(latex, index + textCommand.length);

  if (scan.letterIndex !== null) {
    const letter = latex[scan.letterIndex].toUpperCase();

    return `${latex.slice(0, scan.letterIndex)}${letter}${latex.slice(scan.letterIndex + 1)}`;
  }

  return latex;
}

/** Detects a text-mode LaTeX command at the given string index. */
function latexTextCommandAt(latex: string, index: number): string | null {
  for (const command of ["\\textrm{", "\\text{"]) {
    if (latex.startsWith(command, index)) {
      return command;
    }
  }

  return null;
}

/** Scans one LaTeX text group for the first renderable ASCII letter. */
function scanLatexTextGroup(
  latex: string,
  startIndex: number,
): { letterIndex: number | null; endIndex: number } {
  let depth = 1;

  for (let index = startIndex; index < latex.length; index += 1) {
    const char = latex[index];

    if (char === "\\") {
      index = skipLatexCommand(latex, index);
      continue;
    }

    if (char === "{") {
      depth += 1;
      continue;
    }

    if (char === "}") {
      depth -= 1;

      if (depth === 0) {
        return { letterIndex: null, endIndex: index };
      }

      continue;
    }

    if (isAsciiLetter(char)) {
      return { letterIndex: index, endIndex: index };
    }
  }

  return { letterIndex: null, endIndex: latex.length };
}

/** Skips over a LaTeX command name so nested commands are not capitalized. */
function skipLatexCommand(latex: string, startIndex: number): number {
  let index = startIndex + 1;

  if (index >= latex.length || !isAsciiLetter(latex[index])) {
    return index;
  }

  while (index + 1 < latex.length && isAsciiLetter(latex[index + 1])) {
    index += 1;
  }

  return index;
}

/** Returns true when a string contains exactly one ASCII letter. */
function isAsciiLetter(value: string): boolean {
  return /^[A-Za-z]$/.test(value);
}
