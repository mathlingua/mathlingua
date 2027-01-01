pub use builder::{build_collection_view, build_single_group_view};
pub(crate) use builder::{
    SingleFileViewUpdate, build_collection_view_with_cached_proto_groups,
    build_lightweight_collection_index, build_single_file_view_with_cached_proto_groups,
    collection_title,
};
pub use markdown::render_group_markdown;
pub use model::{
    ArgumentView, CollectionView, DirectoryView, FileView, GroupView, PageView, SectionView,
    TypeEntryView,
};
pub use render::{RenderRegistry, build_render_registry};
pub(crate) use latex::check_collection_latex;
mod builder;
pub(crate) mod latex;
mod markdown;
mod model;
mod render;
