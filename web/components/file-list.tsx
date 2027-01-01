"use client";

import { useEffect, useMemo, useState } from "react";
import { GroupCard } from "./group-card";
import { MarkdownInline, MarkdownText } from "./markdown-text";
import { MathLinguaSource } from "./mathlingua-source";
import type { OutlineState } from "./outline-state";
import styles from "./file-list.module.css";
import type { BreadcrumbCrumb, ReaderNode } from "../lib/presenter";
import {
  buildFileBrowserEntries,
  buildNodeBreadcrumb,
  formatDirectoryLabel,
  makeFileAnchor,
  makeGroupAnchor,
  parentDirectory,
} from "../lib/presenter";
import type { DirectoryView, FileView, GroupView } from "../lib/types";
import type { PageView } from "../lib/types";

const NARROW_OUTLINE_MEDIA_QUERY = "(max-width: 860px)";

/** Props for coordinating outline navigation and selected document state. */
interface FileListProps {
  /** Rendered items of the collection's root `content/_preface_.mlg`, shown on the cover. */
  collectionPreface?: GroupView[];
  /** Original MathLingua source for the collection root's preface, if one exists. */
  collectionPrefaceSource?: string;
  /** Collection title, used as the breadcrumb root and top-level outline label. */
  collectionTitle?: string;
  /** Directory currently shown by the outline browser. */
  currentDirectory: string;
  /** Static export definition key to item id map. */
  definitionItemIds?: Record<string, string>;
  /** Renderable directories in the collection. */
  directories: DirectoryView[];
  /** Renderable files in the collection. */
  files: FileView[];
  /** True while the overall collection manifest or view data is being loaded. */
  isCollectionLoading?: boolean;
  /** True while the selected static-export page payload is being loaded. */
  isSelectedFileLoading?: boolean;
  /** Static-export page load error for the selected file, if one occurred. */
  loadError?: string;
  /** Definition cards loaded lazily by reference key. */
  loadedDefinitions?: Record<string, GroupView>;
  /** Browse the outline without changing the selected page or browser history. */
  onBrowseDirectory: (directory: string) => void;
  /** Called when the outline drawer should be closed. */
  onCloseOutline: () => void;
  /** Called when a reference key should be loaded lazily. */
  onLoadDefinition?: (referenceKey: string) => void;
  /** Open a directory divider page. */
  onNavigateDirectory: (directory: string) => void;
  /** Called when the user selects a file from the outline. */
  onSelectFile: (fileIndex: number) => void;
  /** Called to select a node in the linear reading order (Next/Prev, crumbs, header). */
  onSelectNode: (nodeIndex: number) => void;
  /** Current outline visibility mode. */
  outlineState: OutlineState;
  /** Linear reading order of divider + file nodes. */
  readerNodes: ReaderNode[];
  /** Index of the file currently shown, or -1 when a divider is shown. */
  selectedFileIndex: number;
  /** Index of the current node in the reading order. */
  selectedNodeIndex: number;
  /** Whether resolved expression types are visible. */
  showTypes: boolean;
  /** True when rendered in an embedded host (hides chrome, breadcrumbs, nav buttons). */
  isEmbedded?: boolean;
}

/** Renders the collection outline beside the selected file's group cards. */
export function FileList({
  collectionPreface,
  collectionPrefaceSource,
  collectionTitle,
  currentDirectory,
  definitionItemIds,
  directories,
  files,
  isCollectionLoading = false,
  isEmbedded = false,
  isSelectedFileLoading = false,
  loadError,
  loadedDefinitions,
  onBrowseDirectory,
  onCloseOutline,
  onLoadDefinition,
  onNavigateDirectory,
  onSelectFile,
  onSelectNode,
  outlineState,
  readerNodes,
  selectedFileIndex,
  selectedNodeIndex,
  showTypes,
}: FileListProps) {
  const [definitionTrails, setDefinitionTrails] = useState<
    Record<string, string[]>
  >({});
  const definitionIndex = useMemo(() => buildDefinitionIndex(files), [files]);
  const [showPageSource, setShowPageSource] = useState(false);

  const selectedNode = readerNodes[selectedNodeIndex] ?? readerNodes[0];
  const isDivider = selectedNode?.kind === "divider";
  const activeFileIndex =
    selectedNode?.kind === "file" ? selectedNode.fileIndex : -1;
  const selectedFile = isDivider ? undefined : files[selectedFileIndex];

  useEffect(() => {
    setShowPageSource(false);
  }, [selectedFile?.path]);

  // Support # anchor navigation to top-level items
  useEffect(() => {
    const scrollToAnchor = (anchor: string) => {
      if (!anchor) return;
      const clean = anchor.replace(/^#/, "");
      if (!clean) return;

      const target =
        document.getElementById(`${clean}-description`) ||
        document.getElementById(clean) ||
        document.getElementById(`group-${clean}`) ||
        document.querySelector(`[data-item-id="${clean}"]`);

      if (target) {
        target.scrollIntoView({ behavior: "smooth", block: "start" });
      }
    };

    // Scroll if hash is present when document renders or updates
    let timer2: NodeJS.Timeout | number | undefined;
    const timer = setTimeout(() => {
      if (window.location.hash) {
        scrollToAnchor(window.location.hash);
      }
    }, 100);
    timer2 = setTimeout(() => {
      if (window.location.hash) {
        scrollToAnchor(window.location.hash);
      }
    }, 350);

    const handleHashChange = () => {
      scrollToAnchor(window.location.hash);
    };

    const handleMessage = (e: MessageEvent) => {
      if (e.data && e.data.type === "scroll-to-anchor" && e.data.id) {
        scrollToAnchor(e.data.id);
        try {
          const clean = e.data.id.replace(/^#/, "");
          const newUrl = `${window.location.pathname}${window.location.search}#${clean}`;
          window.history.replaceState(null, "", newUrl);
        } catch (_) {}
      }
    };

    window.addEventListener("hashchange", handleHashChange);
    window.addEventListener("message", handleMessage);

    return () => {
      clearTimeout(timer);
      if (timer2) clearTimeout(timer2);
      window.removeEventListener("hashchange", handleHashChange);
      window.removeEventListener("message", handleMessage);
    };
  }, [selectedFileIndex, isSelectedFileLoading, selectedFile]);

  if (files.length === 0) {
    if (loadError) {
      return (
        <section className={styles.emptyState}>
          <h2>Failed to load collection</h2>
          <p>{loadError}</p>
        </section>
      );
    }

    if (isCollectionLoading) {
      return (
        <div
          className={
            outlineState === "closed"
              ? `${styles.readerLayout} ${styles.outlineClosed}`
              : outlineState === "open"
                ? `${styles.readerLayout} ${styles.outlineOpen}`
                : `${styles.readerLayout} ${styles.outlineAuto}`
          }
        >
          <div
            aria-hidden="true"
            className={styles.outlineBackdrop}
            onClick={onCloseOutline}
          />
          <aside
            aria-hidden="true"
            aria-label="Table of contents"
            className={styles.outlinePanel}
            id="outline"
          >
            <div className={styles.outlineHeader}>
              <span
                className={`${styles.skeletonLine} ${styles.skeletonLineTitle}`}
                style={{ width: "55%" }}
              />
            </div>
            <div className={styles.outlineSkeletonList}>
              <span
                className={`${styles.skeletonLine} ${styles.skeletonLineLong}`}
              />
              <span
                className={`${styles.skeletonLine} ${styles.skeletonLineMedium}`}
              />
              <span
                className={`${styles.skeletonLine} ${styles.skeletonLineLong}`}
              />
              <span
                className={`${styles.skeletonLine} ${styles.skeletonLineShort}`}
              />
              <span
                className={`${styles.skeletonLine} ${styles.skeletonLineMedium}`}
              />
            </div>
          </aside>
          <section className={styles.documentStream}>
            <article className={styles.fileSection}>
              <div className={styles.groupStream}>
                <PageLoadingState />
              </div>
            </article>
          </section>
        </div>
      );
    }

    return (
      <section className={styles.emptyState}>
        <h2>No renderable files found</h2>
        <p>Add Mathlingua files under your collection content directory.</p>
      </section>
    );
  }

  const fileSource =
    selectedFile?.source ||
    selectedFile?.items
      .map((item) => item.source)
      .filter(Boolean)
      .join("\n\n\n") ||
    "";
  const entries = buildFileBrowserEntries(files, directories, currentDirectory);

  const rootLabel = collectionTitle?.trim() || "Contents";
  const parentPath = currentDirectory ? parentDirectory(currentDirectory) : "";
  // Where the "up" control leads: the parent section, or the collection root.
  const upLabel = currentDirectory
    ? parentPath
      ? formatDirectoryLabel(directories, parentPath)
      : rootLabel
    : "";
  // "You are here": the current section title.
  const sectionLabel = currentDirectory
    ? formatDirectoryLabel(directories, currentDirectory)
    : rootLabel;
  // The section-title header is active when its own divider page is showing.
  const isSectionDividerActive =
    isDivider && selectedNode.directory === currentDirectory;
  // A section's optional _preface_.mlg, rendered beneath its title. The root
  // divider (the cover) uses the collection-level preface; other dividers use
  // their own directory's preface.
  const currentDirectoryView = !isDivider
    ? null
    : selectedNode.directory === ""
      ? null
      : directories.find(
          (dir) =>
            dir.path.replace(/^content\//, "") === selectedNode.directory,
        );

  const currentPreface = !isDivider
    ? []
    : selectedNode.directory === ""
      ? (collectionPreface ?? [])
      : (currentDirectoryView?.preface ?? []);

  const currentPrefaceSource = !isDivider
    ? ""
    : selectedNode.directory === ""
      ? collectionPrefaceSource ||
        collectionPreface
          ?.map((item) => item.source)
          .filter(Boolean)
          .join("\n\n\n") ||
        ""
      : currentDirectoryView?.preface_source ||
        currentDirectoryView?.preface
          ?.map((item) => item.source)
          .filter(Boolean)
          .join("\n\n\n") ||
        "";

  const pageSource = isDivider ? currentPrefaceSource : fileSource;

  const prefacePath =
    selectedNode?.directory === ""
      ? "content/_preface_.mlg"
      : `content/${selectedNode?.directory ?? ""}/_preface_.mlg`;

  const pageFilename = isDivider
    ? selectedNode?.title
      ? `${selectedNode.title} (${prefacePath})`
      : prefacePath
    : selectedFile
      ? selectedFile.title
        ? `${selectedFile.title} (${selectedFile.path})`
        : selectedFile.path
      : "";

  const breadcrumb = selectedNode
    ? buildNodeBreadcrumb(directories, selectedNode, rootLabel)
    : [];

  // Prev/Next walk the whole linear reading order (dividers and files alike).
  const previousNodeIndex =
    selectedNodeIndex > 0 ? selectedNodeIndex - 1 : null;
  const nextNodeIndex =
    selectedNodeIndex < readerNodes.length - 1 ? selectedNodeIndex + 1 : null;

  const selectNodeAndScroll = (nodeIndex: number) => {
    onSelectNode(nodeIndex);

    if (typeof window !== "undefined") {
      window.requestAnimationFrame(() => {
        window.scrollTo({ top: 0, behavior: "smooth" });
      });
    }
  };

  const closeOutlineOnNarrowViewport = () => {
    if (
      typeof window !== "undefined" &&
      window.matchMedia(NARROW_OUTLINE_MEDIA_QUERY).matches
    ) {
      onCloseOutline();
    }
  };

  const handleReferenceClick = (rootAnchorId: string, referenceKey: string) => {
    const keys = referenceKey
      .split(/[:,\s]+/)
      .map((k) => k.trim())
      .filter(Boolean);

    const validKeys = keys.filter(
      (key) =>
        definitionIndex.has(key) ||
        loadedDefinitions?.[key] ||
        definitionItemIds?.[key],
    );

    if (validKeys.length === 0) {
      return;
    }

    for (const key of validKeys) {
      onLoadDefinition?.(key);
    }

    setDefinitionTrails((current) => {
      const existingTrail = current[rootAnchorId] ?? [];
      const filtered = existingTrail.filter((k) => !validKeys.includes(k));
      const uniqueValidKeys = Array.from(new Set(validKeys));
      const nextTrail = [...filtered, ...uniqueValidKeys];

      return {
        ...current,
        [rootAnchorId]: nextTrail,
      };
    });
  };

  const handleCloseDefinition = (rootAnchorId: string, index: number) => {
    setDefinitionTrails((current) => {
      const nextTrail = (current[rootAnchorId] ?? []).filter(
        (_, trailIndex) => trailIndex !== index,
      );
      const next = { ...current };

      if (nextTrail.length === 0) {
        delete next[rootAnchorId];
      } else {
        next[rootAnchorId] = nextTrail;
      }

      return next;
    });
  };

  const handleCloseDefinitionTrail = (rootAnchorId: string) => {
    setDefinitionTrails((current) => {
      if (!current[rootAnchorId]) {
        return current;
      }

      const next = { ...current };
      delete next[rootAnchorId];
      return next;
    });
  };

  return (
    <div
      className={
        isEmbedded
          ? `${styles.readerLayout} ${styles.outlineClosed}`
          : outlineState === "auto"
          ? `${styles.readerLayout} ${styles.outlineAuto}`
          : outlineState === "open"
            ? `${styles.readerLayout} ${styles.outlineOpen}`
            : `${styles.readerLayout} ${styles.outlineClosed}`
      }
    >
      {!isEmbedded && (
        <>
          <div
            aria-hidden="true"
            className={styles.outlineBackdrop}
            onClick={onCloseOutline}
          />
          <aside className={styles.outlinePanel}>
        <div className={styles.outlineHeader}>
          <button
            aria-current={isSectionDividerActive ? "page" : undefined}
            className={
              isSectionDividerActive
                ? `${styles.outlineSectionTitle} ${styles.outlineSectionTitleActive}`
                : styles.outlineSectionTitle
            }
            onClick={() => {
              onNavigateDirectory(currentDirectory);
              closeOutlineOnNarrowViewport();
            }}
            title={`Open ${sectionLabel}`}
            type="button"
          >
            {sectionLabel}
          </button>
          {currentDirectory ? (
            <button
              aria-label={`Up to ${upLabel}`}
              className={styles.outlineUp}
              onClick={() => onBrowseDirectory(parentPath)}
              title={`Browse ${upLabel} without changing the page`}
              type="button"
            >
              <span aria-hidden="true" className={styles.outlineUpChevron} />
            </button>
          ) : null}
        </div>
        <nav aria-label="Table of contents">
          <ul className={styles.outlineList}>
            {entries.map((entry) => (
              <li key={`${entry.kind}-${entry.path}`}>
                {entry.kind === "directory" ? (
                  <div className={styles.outlineDirectoryRow}>
                    <button
                      aria-current={
                        isDivider && selectedNode.directory === entry.path
                          ? "page"
                          : undefined
                      }
                      className={
                        isDivider && selectedNode.directory === entry.path
                          ? `${styles.outlineLink} ${styles.outlineLinkDirectory} ${styles.outlineLinkActive}`
                          : `${styles.outlineLink} ${styles.outlineLinkDirectory}`
                      }
                      onClick={() => {
                        onNavigateDirectory(entry.path);
                        closeOutlineOnNarrowViewport();
                      }}
                      type="button"
                    >
                      <ChapterMark />
                      <span className={styles.outlineLinkLabel}>
                        {entry.label}
                      </span>
                    </button>
                    <button
                      aria-label={`Browse ${entry.label}`}
                      className={styles.outlineBrowse}
                      onClick={() => onBrowseDirectory(entry.path)}
                      title={`Browse ${entry.label} without changing the page`}
                      type="button"
                    >
                      <span
                        aria-hidden="true"
                        className={styles.outlineLinkChevron}
                      />
                    </button>
                  </div>
                ) : (
                  <button
                    aria-current={
                      entry.fileIndex === activeFileIndex ? "page" : undefined
                    }
                    className={
                      entry.fileIndex === activeFileIndex
                        ? `${styles.outlineLink} ${styles.outlineLinkFile} ${styles.outlineLinkActive}`
                        : `${styles.outlineLink} ${styles.outlineLinkFile}`
                    }
                    onClick={() => {
                      onSelectFile(entry.fileIndex);
                      closeOutlineOnNarrowViewport();
                    }}
                    type="button"
                  >
                    <span
                      aria-hidden="true"
                      className={styles.outlineFileDot}
                    />
                    <span className={styles.outlineLinkLabel}>
                      {entry.label}
                    </span>
                  </button>
                )}
              </li>
            ))}
          </ul>
        </nav>
      </aside>
    </>
  )}
      <section className={styles.documentStream}>
        <article
          className={`${styles.fileSection} ${styles.pageStageContainer}`}
          id={selectedFile ? makeFileAnchor(selectedFile.path) : undefined}
          key={
            isDivider || !selectedFile
              ? `divider:${selectedNode?.directory ?? ""}`
              : selectedFile.path
          }
        >
          <div
            className={
              showPageSource
                ? `${styles.pageStage} ${styles.pageStageFlipped}`
                : styles.pageStage
            }
          >
            {/* Front face: Rendered content */}
            <div
              aria-hidden={showPageSource}
              className={`${styles.pageFace} ${styles.pageFront}${
                showPageSource ? ` ${styles.pageFaceInactive}` : ""
              }`}
            >
              {!isEmbedded && (
                <div className={styles.pageTopBar}>
                  <div className={styles.pageTopBarBreadcrumb}>
                    <Breadcrumb
                      crumbs={breadcrumb}
                      onNavigate={(directory) => onNavigateDirectory(directory)}
                    />
                  </div>
                  {pageSource ? (
                    <button
                      aria-label="Show page MathLingua source"
                      className={`${styles.iconToggle} ${styles.pageSourceToggle}`}
                      onClick={() => setShowPageSource(true)}
                      tabIndex={showPageSource ? -1 : 0}
                      title="Show page MathLingua source"
                      type="button"
                    >
                      <CodeIcon />
                    </button>
                  ) : null}
                </div>
              )}

              {isDivider || !selectedFile ? (
                <DividerPage
                  definitionIndex={definitionIndex}
                  definitionTrails={definitionTrails}
                  loadedDefinitions={loadedDefinitions}
                  onCloseDefinition={handleCloseDefinition}
                  onCloseDefinitionTrail={handleCloseDefinitionTrail}
                  onReferenceClick={handleReferenceClick}
                  preface={currentPreface}
                  showTypes={showTypes}
                  title={selectedNode?.title ?? rootLabel}
                />
              ) : (
                <div className={styles.groupStream}>
                  {loadError ? <PageLoadError message={loadError} /> : null}
                  {isSelectedFileLoading ? <PageLoadingState /> : null}
                  {selectedFile.items.map((item, itemIndex) => {
                    const fallbackKey = `${activeFileIndex}-${itemIndex}`;
                    const anchorId = makeGroupAnchor(item, fallbackKey);
                    const trail = definitionTrails[anchorId] ?? [];
                    const itemKey =
                      item.id ||
                      `${selectedFile.path}-${item.kind}-${itemIndex}`;

                    if (item.page) {
                      return (
                        <PageItem
                          anchorId={anchorId}
                          definitionIndex={definitionIndex}
                          key={itemKey}
                          loadedDefinitions={loadedDefinitions}
                          onCloseDefinition={handleCloseDefinition}
                          onCloseDefinitionTrail={handleCloseDefinitionTrail}
                          onReferenceClick={handleReferenceClick}
                          page={item.page}
                          showTypes={showTypes}
                          trail={trail}
                        />
                      );
                    }

                    return (
                      <GroupStack
                        anchorId={anchorId}
                        definitionIndex={definitionIndex}
                        group={item}
                        key={itemKey}
                        loadedDefinitions={loadedDefinitions}
                        onCloseDefinition={handleCloseDefinition}
                        onCloseDefinitionTrail={handleCloseDefinitionTrail}
                        onReferenceClick={handleReferenceClick}
                        showTypes={showTypes}
                        trail={trail}
                      />
                    );
                  })}
                </div>
              )}

              {!isEmbedded && readerNodes.length > 1 ? (
                <PageNavigation
                  nextLabel={
                    nextNodeIndex === null
                      ? null
                      : (readerNodes[nextNodeIndex]?.title ?? null)
                  }
                  onNext={() => {
                    if (nextNodeIndex !== null) {
                      selectNodeAndScroll(nextNodeIndex);
                    }
                  }}
                  onPrevious={() => {
                    if (previousNodeIndex !== null) {
                      selectNodeAndScroll(previousNodeIndex);
                    }
                  }}
                  previousLabel={
                    previousNodeIndex === null
                      ? null
                      : (readerNodes[previousNodeIndex]?.title ?? null)
                  }
                />
              ) : null}
            </div>

            {/* Back face: Full page MathLingua source */}
            {pageSource ? (
              <div
                aria-hidden={!showPageSource}
                className={`${styles.pageFace} ${styles.pageBack}${
                  showPageSource ? "" : ` ${styles.pageFaceInactive}`
                }`}
              >
                {!isEmbedded && (
                  <div className={styles.pageTopBar}>
                    <div className={styles.pageTopBarBreadcrumb}>
                      <span className={styles.pageSourceFilename}>
                        {pageFilename}
                      </span>
                    </div>
                    <button
                      aria-label="Show rendered page"
                      className={`${styles.iconToggle} ${styles.pageSourceToggle}`}
                      onClick={() => setShowPageSource(false)}
                      tabIndex={showPageSource ? 0 : -1}
                      title="Show rendered page"
                      type="button"
                    >
                      <CardIcon />
                    </button>
                  </div>
                )}
                <div className={styles.pageSourceContainer}>
                  <div className={styles.pageSourceSheet}>
                    <MathLinguaSource
                      className={styles.pageSourceCode}
                      onReferenceClick={(key) =>
                        handleReferenceClick("page-source", key)
                      }
                      source={pageSource}
                    />
                  </div>
                </div>
              </div>
            ) : null}
          </div>
        </article>
      </section>
    </div>
  );
}

/** Sleek breadcrumb trail shown above the content, marking the current location. */
function Breadcrumb({
  crumbs,
  onNavigate,
}: {
  crumbs: BreadcrumbCrumb[];
  onNavigate: (directory: string) => void;
}) {
  if (crumbs.length <= 1) {
    return null;
  }

  return (
    <nav aria-label="Breadcrumb" className={styles.breadcrumb}>
      <ol className={styles.breadcrumbList}>
        {crumbs.map((crumb, index) => {
          const isLast = index === crumbs.length - 1;

          return (
            <li
              className={styles.breadcrumbItem}
              key={`${crumb.label}-${index}`}
            >
              {crumb.directory !== null && !isLast ? (
                <button
                  className={styles.breadcrumbLink}
                  onClick={() => onNavigate(crumb.directory as string)}
                  type="button"
                >
                  {crumb.label}
                </button>
              ) : (
                <span
                  aria-current={isLast ? "page" : undefined}
                  className={styles.breadcrumbCurrent}
                >
                  {crumb.label}
                </span>
              )}
              {isLast ? null : (
                <span
                  aria-hidden="true"
                  className={styles.breadcrumbSeparator}
                />
              )}
            </li>
          );
        })}
      </ol>
    </nav>
  );
}

/**
 * Abstract bookmark glyph marking a section (a "chapter") the reader can open.
 * Deliberately not a folder: it reads as a place-marker in a book.
 */
function ChapterMark() {
  return (
    <svg
      aria-hidden="true"
      className={styles.outlineChapterMark}
      fill="none"
      viewBox="0 0 16 16"
    >
      <path
        d="M4.75 3.1a.85.85 0 0 1 .85-.85h4.8a.85.85 0 0 1 .85.85v10.05L8 10.9l-3.25 2.25V3.1Z"
        stroke="currentColor"
        strokeLinejoin="round"
        strokeWidth="1.3"
      />
    </svg>
  );
}

/**
 * Chapter-opener header shown when the reader lands on a section's page. It
 * announces the move into a new part of the collection, like a book divider.
 */
function DefinitionTrail({
  anchorId,
  definitionIndex,
  loadedDefinitions,
  onCloseDefinition,
  onCloseDefinitionTrail,
  onReferenceClick,
  showTypes,
  trail,
}: {
  anchorId: string;
  definitionIndex: Map<string, DefinitionIndexEntry>;
  loadedDefinitions?: Record<string, GroupView>;
  onCloseDefinition: (rootAnchorId: string, index: number) => void;
  onCloseDefinitionTrail: (rootAnchorId: string) => void;
  onReferenceClick: (rootAnchorId: string, referenceKey: string) => void;
  showTypes: boolean;
  trail: string[];
}) {
  if (trail.length === 0) {
    return null;
  }

  return (
    <div className={styles.definitionTrail}>
      <button
        aria-label="Close all definitions"
        className={styles.definitionTrailClose}
        onClick={() => onCloseDefinitionTrail(anchorId)}
        title="Close all definitions"
        type="button"
      >
        <DefinitionTrailCloseIcon />
      </button>
      {trail.map((referenceKey, trailIndex) => {
        const definition =
          definitionIndex.get(referenceKey)?.group ??
          loadedDefinitions?.[referenceKey];

        if (!definition) {
          return <LoadingDefinition key={`${referenceKey}-${trailIndex}`} />;
        }

        return (
          <div
            className={styles.definitionTrailItem}
            key={`${referenceKey}-${trailIndex}`}
          >
            <GroupCard
              anchorId={`${makeGroupAnchor(
                definition,
                `${anchorId}-definition-${trailIndex}`,
              )}-definition-${trailIndex}`}
              collapsibleProof
              group={definition}
              showTypes={showTypes}
              onClose={() => onCloseDefinition(anchorId, trailIndex)}
              onReferenceClick={(nextReferenceKey) =>
                onReferenceClick(anchorId, nextReferenceKey)
              }
            />
          </div>
        );
      })}
    </div>
  );
}

function GroupStack({
  anchorId,
  definitionIndex,
  group,
  loadedDefinitions,
  onCloseDefinition,
  onCloseDefinitionTrail,
  onReferenceClick,
  showTypes,
  trail,
}: {
  anchorId: string;
  definitionIndex: Map<string, DefinitionIndexEntry>;
  group: GroupView;
  loadedDefinitions?: Record<string, GroupView>;
  onCloseDefinition: (rootAnchorId: string, index: number) => void;
  onCloseDefinitionTrail: (rootAnchorId: string) => void;
  onReferenceClick: (rootAnchorId: string, referenceKey: string) => void;
  showTypes: boolean;
  trail: string[];
}) {
  return (
    <div className={styles.definitionStack}>
      <GroupCard
        anchorId={anchorId}
        group={group}
        showTypes={showTypes}
        onReferenceClick={(referenceKey) =>
          onReferenceClick(anchorId, referenceKey)
        }
      >
        <DefinitionTrail
          anchorId={anchorId}
          definitionIndex={definitionIndex}
          loadedDefinitions={loadedDefinitions}
          onCloseDefinition={onCloseDefinition}
          onCloseDefinitionTrail={onCloseDefinitionTrail}
          onReferenceClick={onReferenceClick}
          showTypes={showTypes}
          trail={trail}
        />
      </GroupCard>
    </div>
  );
}

/**
 * A divider page: the collection root or a directory shown as its own stop in
 * the reading order. Without a preface the title is centered (a book part
 * divider); with a `_preface_.mlg` the title sits at the top and the preface
 * content renders beneath it.
 */
function DividerPage({
  definitionIndex,
  definitionTrails,
  loadedDefinitions,
  onCloseDefinition,
  onCloseDefinitionTrail,
  onReferenceClick,
  preface,
  showTypes,
  title,
}: {
  definitionIndex: Map<string, DefinitionIndexEntry>;
  definitionTrails: Record<string, string[]>;
  loadedDefinitions?: Record<string, GroupView>;
  onCloseDefinition: (rootAnchorId: string, index: number) => void;
  onCloseDefinitionTrail: (rootAnchorId: string) => void;
  onReferenceClick: (rootAnchorId: string, referenceKey: string) => void;
  preface: GroupView[];
  showTypes: boolean;
  title: string;
}) {
  if (preface.length > 0) {
    return (
      <div className={styles.groupStream}>
        <header className={styles.dividerHead}>
          <h1 className={styles.dividerHeadTitle}>{title}</h1>
          <span aria-hidden="true" className={styles.dividerRule} />
        </header>
        {preface.map((item, index) => {
          const anchorId = makeGroupAnchor(item, `preface-${index}`);
          const key = item.id || `preface-${index}`;
          return item.page ? (
            <PageItem
              anchorId={anchorId}
              definitionIndex={definitionIndex}
              key={key}
              loadedDefinitions={loadedDefinitions}
              onCloseDefinition={onCloseDefinition}
              onCloseDefinitionTrail={onCloseDefinitionTrail}
              onReferenceClick={onReferenceClick}
              page={item.page}
              showTypes={showTypes}
              trail={definitionTrails[anchorId] ?? []}
            />
          ) : (
            <GroupStack
              anchorId={anchorId}
              definitionIndex={definitionIndex}
              group={item}
              key={key}
              loadedDefinitions={loadedDefinitions}
              onCloseDefinition={onCloseDefinition}
              onCloseDefinitionTrail={onCloseDefinitionTrail}
              onReferenceClick={onReferenceClick}
              showTypes={showTypes}
              trail={definitionTrails[anchorId] ?? []}
            />
          );
        })}
      </div>
    );
  }

  return (
    <div className={styles.dividerPage}>
      <div className={styles.dividerCenter}>
        <h1 className={styles.dividerTitle}>{title}</h1>
        <span aria-hidden="true" className={styles.dividerRule} />
      </div>
    </div>
  );
}

function PageLoadingState() {
  return (
    <div
      aria-label="Loading page"
      className={styles.pageSkeleton}
      role="status"
    >
      <div aria-hidden="true" className={styles.skeletonTextBlock}>
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineHeading}`}
        />
        <span className={`${styles.skeletonLine} ${styles.skeletonLineFull}`} />
        <span className={`${styles.skeletonLine} ${styles.skeletonLineLong}`} />
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineMediumLong}`}
        />
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineShort}`}
        />
      </div>
      <div aria-hidden="true" className={styles.skeletonTextBlock}>
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineSubheading}`}
        />
        <span className={`${styles.skeletonLine} ${styles.skeletonLineFull}`} />
        <span className={`${styles.skeletonLine} ${styles.skeletonLineLong}`} />
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineMedium}`}
        />
        <span className={`${styles.skeletonLine} ${styles.skeletonLineTiny}`} />
      </div>
      <div aria-hidden="true" className={styles.skeletonTextBlock}>
        <span className={`${styles.skeletonLine} ${styles.skeletonLineFull}`} />
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineMediumLong}`}
        />
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineMedium}`}
        />
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineShort}`}
        />
      </div>
    </div>
  );
}

function PageLoadError({ message }: { message: string }) {
  return (
    <div className={styles.loadError} role="alert">
      Could not load page data: {message}
    </div>
  );
}

function LoadingDefinition() {
  return (
    <div
      aria-label="Loading definition"
      className={styles.definitionSkeleton}
      role="status"
    >
      <div aria-hidden="true" className={styles.skeletonCard}>
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineTitle}`}
        />
        <span className={styles.skeletonDivider} />
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineMedium}`}
        />
        <span className={`${styles.skeletonLine} ${styles.skeletonLineLong}`} />
        <span
          className={`${styles.skeletonLine} ${styles.skeletonLineShort}`}
        />
      </div>
    </div>
  );
}

function PageItem({
  anchorId,
  definitionIndex,
  loadedDefinitions,
  onCloseDefinition,
  onCloseDefinitionTrail,
  onReferenceClick,
  page,
  showTypes,
  trail,
}: {
  anchorId: string;
  definitionIndex: Map<string, DefinitionIndexEntry>;
  loadedDefinitions?: Record<string, GroupView>;
  onCloseDefinition: (rootAnchorId: string, index: number) => void;
  onCloseDefinitionTrail: (rootAnchorId: string) => void;
  onReferenceClick: (rootAnchorId: string, referenceKey: string) => void;
  page: PageView;
  showTypes: boolean;
  trail: string[];
}) {
  if (page.kind === "Text") {
    return (
      <section
        className={`${styles.pageItem} ${styles.pageText}`}
        id={anchorId}
      >
        <MarkdownText
          onReferenceClick={(referenceKey) =>
            onReferenceClick(anchorId, referenceKey)
          }
          text={page.text}
        />
        <DefinitionTrail
          anchorId={anchorId}
          definitionIndex={definitionIndex}
          loadedDefinitions={loadedDefinitions}
          onCloseDefinition={onCloseDefinition}
          onCloseDefinitionTrail={onCloseDefinitionTrail}
          onReferenceClick={onReferenceClick}
          showTypes={showTypes}
          trail={trail}
        />
      </section>
    );
  }

  return (
    <section
      className={`${styles.pageItem} ${styles[`page${page.kind}`] ?? ""}`}
      id={anchorId}
    >
      <PageHeading kind={page.kind} text={page.text} />
    </section>
  );
}

function PageHeading({ kind, text }: { kind: string; text: string }) {
  switch (kind) {
    case "Title":
      return (
        <h1>
          <MarkdownInline text={text} />
        </h1>
      );
    case "SectionTitle":
      return (
        <h2>
          <MarkdownInline text={text} />
        </h2>
      );
    case "SubsectionTitle":
      return (
        <h3>
          <MarkdownInline text={text} />
        </h3>
      );
    default:
      return (
        <h3>
          <MarkdownInline text={text} />
        </h3>
      );
  }
}

function PageNavigation({
  nextLabel,
  onNext,
  onPrevious,
  previousLabel,
}: {
  nextLabel: string | null;
  onNext: () => void;
  onPrevious: () => void;
  previousLabel: string | null;
}) {
  return (
    <nav aria-label="Page navigation" className={styles.pageNavigation}>
      {previousLabel ? (
        <button
          aria-label={`Previous: ${previousLabel}`}
          className={styles.pageNavButton}
          onClick={onPrevious}
          title={`Previous: ${previousLabel}`}
          type="button"
        >
          <PageNavigationIcon direction="previous" />
          <span className={styles.pageNavText}>
            <span className={styles.pageNavLabel}>Previous</span>
            <span className={styles.pageNavTitle}>{previousLabel}</span>
          </span>
        </button>
      ) : null}
      {nextLabel ? (
        <button
          aria-label={`Next: ${nextLabel}`}
          className={`${styles.pageNavButton} ${styles.pageNavButtonNext}`}
          onClick={onNext}
          title={`Next: ${nextLabel}`}
          type="button"
        >
          <span className={styles.pageNavText}>
            <span className={styles.pageNavLabel}>Next</span>
            <span className={styles.pageNavTitle}>{nextLabel}</span>
          </span>
          <PageNavigationIcon direction="next" />
        </button>
      ) : null}
    </nav>
  );
}

function PageNavigationIcon({ direction }: { direction: "next" | "previous" }) {
  const path = direction === "next" ? "M8 5l7 7-7 7" : "M16 5l-7 7 7 7";

  return (
    <svg
      aria-hidden="true"
      className={styles.pageNavIcon}
      focusable="false"
      viewBox="0 0 24 24"
    >
      <path d={path} />
    </svg>
  );
}

interface DefinitionIndexEntry {
  group: GroupView;
}

function buildDefinitionIndex(
  files: FileView[],
): Map<string, DefinitionIndexEntry> {
  const definitions = new Map<string, DefinitionIndexEntry>();

  for (const file of files) {
    for (const group of file.items) {
      for (const key of group.definition_keys ?? []) {
        if (!definitions.has(key)) {
          definitions.set(key, { group });
        }
      }
    }
  }

  return definitions;
}

function DefinitionTrailCloseIcon() {
  return (
    <svg
      aria-hidden="true"
      className={styles.definitionTrailCloseIcon}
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
      className={styles.pageSourceToggleIcon}
      viewBox="0 0 24 24"
    >
      <polyline points="16 18 22 12 16 6" />
      <polyline points="8 6 2 12 8 18" />
    </svg>
  );
}

function CardIcon() {
  return (
    <svg
      aria-hidden="true"
      className={styles.pageSourceToggleIcon}
      viewBox="0 0 24 24"
    >
      <rect height="16" rx="2" ry="2" width="18" x="3" y="4" />
      <line x1="3" x2="21" y1="9" y2="9" />
    </svg>
  );
}
