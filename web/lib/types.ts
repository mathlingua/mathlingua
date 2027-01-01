/** Serialized view model emitted by the Rust backend for an entire collection. */
export type CollectionView = {
  /** Human-readable collection title derived from the collection root. */
  title: string;
  /** Renderable directories, already ordered by the backend. */
  directories: DirectoryView[];
  /** Renderable source files, already ordered by the backend. */
  files: FileView[];
  /** Rendered items of the collection's optional root `content/_preface_.mlg`,
   * shown on the cover page beneath the collection title. */
  preface?: GroupView[];
  /** Original MathLingua source for the collection root's preface, if one exists. */
  preface_source?: string;
};

/** Lightweight manifest loaded first by a static export. */
export type CollectionManifest = {
  /** Export data schema version. */
  schemaVersion: number;
  /** Human-readable collection title. */
  title: string;
  /** Rendered items of the collection's optional root `content/_preface_.mlg`,
   * shown on the cover page beneath the collection title. */
  preface?: GroupView[];
  /** Original MathLingua source for the collection root's preface, if one exists. */
  preface_source?: string;
  /** Renderable directories, already ordered by the backend. */
  directories: DirectoryView[];
  /** Lightweight file entries, already ordered by the backend. */
  files: FileManifest[];
  /** Definition reference key to top-level item id. */
  definitions: Record<string, string>;
  /** Top-level item id to JSON path under the static data root. */
  items: Record<string, string>;
};

/** Lightweight manifest entry for one source page. */
export type FileManifest = {
  /** File path relative to the collection root when possible. */
  path: string;
  /** Optional display title supplied by a directory toc file. */
  title: string | null;
  /** JSON path under the static data root for the page payload. */
  dataPath: string;
};

/** Static page payload containing ordered item ids for one source file. */
export type PageData = {
  /** File path relative to the collection root when possible. */
  path: string;
  /** Optional display title supplied by a directory toc file. */
  title: string | null;
  /** Ordered top-level item ids for the page. */
  itemIds: string[];
  /** Original MathLingua source for the entire file. */
  source?: string;
};

/** Serialized view model for one MathLingua source directory. */
export type DirectoryView = {
  /** Directory path relative to the collection root when possible. */
  path: string;
  /** Optional display title supplied by a directory toc file. */
  title: string | null;
  /** Rendered items of the directory's optional `_preface_.mlg`, shown on the
   * section page beneath the title. Absent or empty when there is no preface. */
  preface?: GroupView[];
  /** Original MathLingua source for the directory's preface, if one exists. */
  preface_source?: string;
};

/** Serialized view model for one MathLingua source file. */
export type FileView = {
  /** File path relative to the collection root when possible. */
  path: string;
  /** Optional display title supplied by a directory toc file. */
  title: string | null;
  /** Original MathLingua source for the entire file. */
  source?: string;
  /** Top-level groups rendered from the file. */
  items: GroupView[];
};

/** Serialized view model for one top-level MathLingua group card. */
export type GroupView = {
  /** Stable UUID from the top-level `Id:` section. */
  id: string;
  /** Structural group kind, such as `Declares`, `Refines`, or `Theorem`. */
  kind: string;
  /** Reference keys that resolve to this group when rendered math is clicked. */
  definition_keys: string[];
  /** Raw bracket heading text, if the source group had one. */
  heading: string | null;
  /** Backend-rendered LaTeX title for the group card, if available. */
  heading_latex: string | null;
  /**
   * `name ::= …` destructuring of each destructured header parameter (e.g.
   * `H ::= (X', *', e')`), rendered as LaTeX and shown as lines beneath the
   * title. Absent/empty when there are no destructured parameters.
   */
  parameter_destructurings?: string[];
  /** Optional prose rendered directly in the card body. */
  body_text: string | null;
  /** Optional rendered `Appendix: . description:` prose attached to the card for preview expansion. */
  description_text?: string | null;
  /** Optional theorem proof rendered as prose immediately after the card. */
  proof_text?: string | null;
  /** Source for the theorem proof's source/rendered toggle. */
  proof_source?: string | null;
  /** Direct page content for document headings/prose instead of card content. */
  page: PageView | null;
  /** Original MathLingua source for this top-level group. */
  source: string;
  /** True when the item's Appendix justification includes `. unverified:` steps. */
  has_unverified_justifications?: boolean;
  /** Rendered sections belonging to the group. */
  sections: SectionView[];
};

/** Direct document-flow item rendered outside cards. */
export type PageView = {
  /** Page item kind, such as `Title`, `SectionTitle`, `SubsectionTitle`, or `Text`. */
  kind: string;
  /** Quote-stripped text content. */
  text: string;
};

/** Serialized view model for one labeled section inside a group. */
export type SectionView = {
  /** Section label without the trailing colon. */
  label: string;
  /** Raw inline argument after the section label, if one was present. */
  inline_argument: string | null;
  /** Backend-rendered LaTeX for the inline argument, if available. */
  inline_latex: string | null;
  /** Resolved inline resource or author/person reference, if available. */
  inline_reference?: InlineReferenceView | null;
  /** Resolved expression types for the inline formulation, when available. */
  inline_type_info?: TypeEntryView[];
  /** Block arguments nested under this section. */
  arguments: ArgumentView[];
};

/** Resolved inline `$resource` or `@person`/author citation on a section header. */
export type InlineReferenceView = {
  /** Original citation source, without optional quotes. */
  source: string;
  /** Human-readable display label. */
  text: string;
  /** Optional direct external URL (such as a PDF page link). */
  href?: string | null;
  /** Reference key resolving to the target `Resource:` or `Person:` card. */
  reference_key?: string | null;
};

/** Serialized representation of a section argument. */
export type ArgumentView =
  | {
      /** Formulation arguments can render as LaTeX or fall back to source text. */
      kind: "formulation";
      /** Raw formulation text from the source file. */
      text: string;
      /** Backend-rendered LaTeX when parsing and rendering succeeded. */
      latex: string | null;
      /** Resolved types for the formulation and each of its subexpressions. */
      type_info?: TypeEntryView[];
      /**
       * The `[:label:]` of a labeled specification (e.g. `1`), shown as a
       * right-justified tag. Absent for an ordinary formulation.
       */
      label?: string | null;
      /**
       * The `(:label:)` citation of a referenced specification, shown as a
       * right-justified tag. Absent for an unreferenced formulation.
       */
      reference_label?: string | null;
    }
  | {
      /** Plain text arguments render as prose. */
      kind: "text";
      /** Text content after source quoting has been removed. */
      text: string;
      /** Backend-rendered LaTeX for documented called/written text. */
      latex: string | null;
      /**
       * Optional label for labeled text (e.g. `[label]: "text"`).
       */
      label?: string | null;
    }
  | {
      /** A resolved bibliographic `$resource` or `@person`/author citation. */
      kind: "reference";
      /** Original citation source, without optional quotes. */
      source: string;
      /** Resource title with authors, person name, or source when unresolved. */
      text: string;
      /** Direct or page-adjusted resource URL, when one was declared. */
      href: string | null;
      /** Reference key resolving to the target `Resource:` or `Person:` card. */
      reference_key?: string | null;
      /**
       * Optional label for labeled reference (e.g. `[label]: $resource`).
       */
      label?: string | null;
    }
  | {
      /** Nested group arguments recursively contain rendered sections. */
      kind: "group";
      /** Raw nested group heading, if present. */
      heading: string | null;
      /** Rendered sections inside the nested group. */
      sections: SectionView[];
    };

/** One expression or subexpression and its resolved type predicates. */
export type TypeEntryView = {
  /** Nesting depth beneath the line's outermost formulation. */
  depth: number;
  /** MathLingua source spelling of the expression. */
  text: string;
  /** Resolved type predicates, such as `is \\real`. */
  types: string[];
};
