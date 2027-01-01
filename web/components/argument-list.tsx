import { ArgumentView } from "../lib/types";
import { LatexRenderer } from "./latex-renderer";
import { MarkdownInline, MarkdownText } from "./markdown-text";
import { MathLinguaInline } from "./mathlingua-inline";
import { TypeAnnotations } from "./type-annotations";
import styles from "./argument-list.module.css";
import sectionStyles from "./section-content.module.css";

/** Props for rendering the recursive list of section arguments. */
interface ArgumentListProps {
  /** Arguments nested under the current section. */
  arguments: ArgumentView[];
  /** Called when rendered math references another definition. */
  onReferenceClick?: (referenceKey: string) => void;
  /** Whether resolved expression types are visible. */
  showTypes?: boolean;
}

/** Renders formulation, text, and nested-group section arguments. */
export function ArgumentList({
  arguments: items,
  onReferenceClick,
  showTypes = false,
}: ArgumentListProps) {
  return (
    <ul className={styles.list}>
      {items.map((argument, index) => (
        <li
          className={
            argument.kind === "group"
              ? `${styles.item} ${styles.itemGroup}`
              : styles.item
          }
          key={`${argument.kind}-${index}`}
        >
          {argument.kind === "formulation" ? (
            <div className={styles.formulationBlock}>
              {argument.label || argument.reference_label ? (
                <div className={styles.labeledFormulation}>
                  {argument.latex ? (
                    <span
                      className={`${styles.formulationLine} ${styles.formulationLineLatex}`}
                    >
                      <LatexRenderer
                        latex={argument.latex}
                        onReferenceClick={onReferenceClick}
                      />
                    </span>
                  ) : (
                    <MathLinguaInline
                      className={styles.formulationLine}
                      text={argument.text}
                    />
                  )}
                  {argument.label && (
                    <span className={styles.formulationLabel}>
                      [{argument.label}]
                    </span>
                  )}
                  {argument.reference_label && (
                    <span className={styles.formulationLabel}>
                      ({argument.reference_label})
                    </span>
                  )}
                </div>
              ) : argument.latex ? (
                <span
                  className={`${styles.formulationLine} ${styles.formulationLineLatex}`}
                >
                  <LatexRenderer
                    latex={argument.latex}
                    onReferenceClick={onReferenceClick}
                  />
                </span>
              ) : (
                <MathLinguaInline
                  className={styles.formulationLine}
                  text={argument.text}
                />
              )}
              {showTypes && (argument.type_info?.length ?? 0) > 0 ? (
                <TypeAnnotations entries={argument.type_info ?? []} />
              ) : null}
            </div>
          ) : null}
          {argument.kind === "text" ? (
            argument.label ? (
              <div className={styles.labeledFormulation}>
                {argument.latex ? (
                  <span
                    className={`${styles.textLine} ${styles.formulationLineLatex}`}
                  >
                    <LatexRenderer
                      latex={argument.latex}
                      onReferenceClick={onReferenceClick}
                    />
                  </span>
                ) : (
                  <div className={styles.textLine}>
                    <MarkdownText
                      onReferenceClick={onReferenceClick}
                      text={argument.text}
                    />
                  </div>
                )}
                <span className={styles.formulationLabel}>
                  [{argument.label}]
                </span>
              </div>
            ) : argument.latex ? (
              <span
                className={`${styles.textLine} ${styles.formulationLineLatex}`}
              >
                <LatexRenderer
                  latex={argument.latex}
                  onReferenceClick={onReferenceClick}
                />
              </span>
            ) : (
              <div className={styles.textLine}>
                <MarkdownText
                  onReferenceClick={onReferenceClick}
                  text={argument.text}
                />
              </div>
            )
          ) : null}
          {argument.kind === "reference" ? (
            argument.label ? (
              <div className={styles.labeledFormulation}>
                <InlineReferenceDisplay
                  href={argument.href}
                  onReferenceClick={onReferenceClick}
                  referenceKey={argument.reference_key}
                  source={argument.source}
                  text={argument.text}
                />
                <span className={styles.formulationLabel}>
                  [{argument.label}]
                </span>
              </div>
            ) : (
              <InlineReferenceDisplay
                href={argument.href}
                onReferenceClick={onReferenceClick}
                referenceKey={argument.reference_key}
                source={argument.source}
                text={argument.text}
              />
            )
          ) : null}
          {argument.kind === "group" ? (
            <div className={styles.nestedGroup}>
              {argument.heading ? (
                <p className={styles.nestedHeading}>[{argument.heading}]</p>
              ) : null}
              {argument.sections.map((section, sectionIndex) => (
                <section
                  className={styles.nestedSection}
                  key={`${section.label}-${sectionIndex}`}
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
                  {showTypes && (section.inline_type_info?.length ?? 0) > 0 ? (
                    <TypeAnnotations entries={section.inline_type_info ?? []} />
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
        </li>
      ))}
    </ul>
  );
}

/** Renders a resolved resource or author/person reference; clicking opens its card when linked. */
export function InlineReferenceDisplay({
  href,
  onReferenceClick,
  referenceKey,
  source,
  text,
}: {
  href?: string | null;
  onReferenceClick?: (referenceKey: string) => void;
  referenceKey?: string | null;
  source: string;
  text: string;
}) {
  const safeHref = href && isSafeReferenceHref(href) ? href : null;

  if (referenceKey && onReferenceClick) {
    return (
      <span className={styles.referenceInlineGroup}>
        <button
          className={styles.referenceButton}
          data-mlg-ref={referenceKey}
          onClick={() => onReferenceClick(referenceKey)}
          title={source}
          type="button"
        >
          <MarkdownInline text={text} />
        </button>
        {safeHref ? (
          <a
            aria-label={`Open external link for ${text}`}
            className={styles.referenceExternalLink}
            href={safeHref}
            rel="noreferrer"
            target="_blank"
            title={safeHref}
          >
            <svg
              aria-hidden="true"
              className={styles.referenceExternalIcon}
              focusable="false"
              viewBox="0 0 24 24"
            >
              <path d="M14 5h5v5" />
              <path d="M10 14 19 5" />
              <path d="M19 14v4a2 2 0 0 1-2 2H6a2 2 0 0 1-2-2V7a2 2 0 0 1 2-2h4" />
            </svg>
          </a>
        ) : null}
      </span>
    );
  }

  if (safeHref) {
    return (
      <a
        className={styles.referenceLink}
        href={safeHref}
        rel="noreferrer"
        target="_blank"
        title={source}
      >
        <MarkdownInline text={text} />
      </a>
    );
  }

  return (
    <span className={styles.referenceText} title={source}>
      <MarkdownInline text={text} />
    </span>
  );
}

function isSafeReferenceHref(href: string): boolean {
  return /^https?:\/\//i.test(href);
}
