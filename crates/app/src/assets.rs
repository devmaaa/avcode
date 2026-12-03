use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString, assets::Assets};

// The Lucide icons the app draws beyond the component library's default set:
// the permission shield, the thread status marks, the pin, and the title
// row's new-thread and new-child-thread actions, and the edit mark of a
// tool call, the question mark of a question card, and the marks of the
// empty archive and of a search with no results.
gpui_kit::assets::icon_assets!(
    AppIcons,
    [
        Shield,
        CirclePause,
        Pin,
        SquarePen,
        GitBranchPlus,
        GitBranch,
        Pencil,
        MessageCircleQuestionMark,
        Archive,
        SearchX,
        FolderPlus,
        Star,
        SlidersHorizontal,
        ListFilter,
        Terminal,
        Hand
    ]
);

pub(crate) const MARK: &str = "avcode/mark.svg";

#[derive(Debug)]
pub(crate) struct AppAssets;

impl AssetSource for AppAssets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some(mark) = crate::surface::harness_mark::asset(path) {
            return Ok(Some(Cow::Borrowed(mark)));
        }
        if path == MARK {
            return Ok(Some(Cow::Borrowed(include_bytes!(
                "../../../branding/mark.svg"
            ))));
        }
        match AppIcons.load(path)? {
            Some(asset) => Ok(Some(asset)),
            None => Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = Assets.list(path)?;
        paths.extend(AppIcons.list(path)?);
        Ok(paths)
    }
}
