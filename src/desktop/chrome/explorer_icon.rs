use crate::desktop::theme::Accent;
use gpui_kit::{AnyElement, Hsla, IntoElement, ParentElement, Pixels, Styled, div, px, rgb, svg};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::desktop) enum ExplorerIcon {
    Column,
    Required,
    Primary,
    Key,
    Foreign,
    Index,
    DefaultValue,
    SortPair,
    FolderClosed,
    FolderOpen,
    Database,
    Schema,
    Table,
    Collection,
    Keyspace,
    SqlFile,
    JsonFile,
    RedisFile,
    Ddl,
    Filegroup,
    Principal,
    Collation,
    DatabaseObjects,
    ServerObjects,
    QueryFiles,
    VirtualViews,
    Sessions,
    Console,
    QueryMenu,
}

macro_rules! asset {
    ($name:literal) => {
        (
            concat!("explorer/", $name, ".svg"),
            include_bytes!(concat!("../../../assets/explorer/", $name, ".svg")) as &[u8],
        )
    };
}

// The badge defines its outline once. A wider stroke around that same outline
// clears one pixel of space in the separately tinted folder layer.
macro_rules! masked_surface {
    ($name:literal, $badge:literal, $outline:literal) => {
        (
            concat!("explorer/", $name, ".svg"),
            concat!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><defs>"##,
                include_str!(concat!("../../../assets/explorer/", $badge, ".svg")),
                r##"<mask id="badge-gap" maskUnits="userSpaceOnUse" x="0" y="0" width="16" height="16">
  <rect width="16" height="16" fill="white"/>
  <use href="#badge-outline" fill="black" stroke="black" stroke-width="2.875" stroke-linejoin="round"/>
</mask></defs>
<path d=""##, $outline, r##"" fill="currentColor" fill-opacity=".26" stroke="currentColor" stroke-width=".875" stroke-linejoin="round" mask="url(#badge-gap)"/>
</svg>"##
            )
            .as_bytes(),
        )
    };
}

macro_rules! masked_folder {
    ($name:literal, $badge:literal) => {
        masked_surface!(
            $name,
            $badge,
            "M.5 2.5a1 1 0 0 1 1-1h4l2 2h5a1 1 0 0 1 1 1v7a1 1 0 0 1-1 1h-11a1 1 0 0 1-1-1Z"
        )
    };
}

impl ExplorerIcon {
    pub(super) const SIZE: Pixels = px(16.);

    pub(in crate::desktop) const ALL: [Self; 29] = [
        Self::Column,
        Self::Required,
        Self::Primary,
        Self::Key,
        Self::Foreign,
        Self::Index,
        Self::DefaultValue,
        Self::SortPair,
        Self::FolderClosed,
        Self::FolderOpen,
        Self::Database,
        Self::Schema,
        Self::Table,
        Self::Collection,
        Self::Keyspace,
        Self::SqlFile,
        Self::JsonFile,
        Self::RedisFile,
        Self::Ddl,
        Self::Filegroup,
        Self::Principal,
        Self::Collation,
        Self::DatabaseObjects,
        Self::ServerObjects,
        Self::QueryFiles,
        Self::VirtualViews,
        Self::Sessions,
        Self::Console,
        Self::QueryMenu,
    ];
    pub(super) fn assets() -> impl Iterator<Item = (&'static str, &'static [u8])> {
        Self::ALL
            .into_iter()
            .filter(|icon| *icon != Self::VirtualViews)
            .map(Self::asset)
            .chain(Self::ALL.into_iter().filter_map(Self::base_layer))
            .chain([
                asset!("column-accent"),
                asset!("expand"),
                asset!("collapse"),
            ])
    }

    const fn asset(self) -> (&'static str, &'static [u8]) {
        match self {
            Self::Column => asset!("column"),
            Self::Required => asset!("column-required"),
            Self::Primary => asset!("column-primary"),
            Self::Key => asset!("key"),
            Self::Foreign => asset!("foreign-key"),
            Self::Index => asset!("index"),
            Self::DefaultValue => asset!("default-value"),
            Self::SortPair => asset!("sort-pair"),
            Self::Sessions => asset!("sessions"),
            Self::QueryMenu => asset!("query-menu"),
            Self::Console => asset!("console"),
            Self::FolderClosed | Self::VirtualViews => asset!("folder-closed"),
            Self::FolderOpen => asset!("folder-open"),
            Self::Database => asset!("database"),
            Self::Schema => asset!("schema"),
            Self::Table => asset!("table"),
            Self::Collection => asset!("collection"),
            Self::Keyspace => asset!("keyspace"),
            Self::SqlFile => asset!("query-sql"),
            Self::JsonFile => asset!("query-json"),
            Self::RedisFile => asset!("query-redis"),
            Self::Ddl => asset!("ddl"),
            Self::Filegroup => asset!("filegroup"),
            Self::Principal => asset!("principal"),
            Self::Collation => asset!("collation"),
            Self::DatabaseObjects => asset!("database-folder-badge"),
            Self::ServerObjects => asset!("server-folder-badge"),
            Self::QueryFiles => asset!("query-folder-badge"),
        }
    }

    const fn base_layer(self) -> Option<(&'static str, &'static [u8])> {
        match self {
            Self::Sessions => Some(asset!("virtual-grid")),
            Self::Primary => Some(asset!("column-primary-base")),
            Self::DatabaseObjects => Some(masked_folder!("group-folder", "database-folder-badge")),
            Self::ServerObjects => {
                Some(masked_folder!("server-group-folder", "server-folder-badge"))
            }
            Self::QueryFiles => Some(masked_folder!("query-group-folder", "query-folder-badge")),
            Self::Filegroup => Some(masked_folder!("filegroup-folder", "filegroup")),
            Self::SqlFile => Some(masked_surface!(
                "query-sql-sheet",
                "query-sql",
                "M2 2.5h8a2 2 0 0 1 2 2v8.75H5.5a2 2 0 0 1-2-2V4.5h-3v-.5A1.5 1.5 0 0 1 2 2.5Z"
            )),
            _ => None,
        }
    }

    pub(in crate::desktop) fn ink(self, dark: bool, selected: bool) -> Hsla {
        let accent = match self {
            Self::VirtualViews => return rgb(if dark { 0xb180fa } else { 0x7540aa }).into(),
            Self::Database
            | Self::Sessions
            | Self::FolderOpen
            | Self::FolderClosed
            | Self::Filegroup
            | Self::DatabaseObjects
            | Self::ServerObjects
            | Self::QueryFiles
            | Self::SqlFile
            | Self::Principal => Accent::Blue,
            Self::Column
            | Self::Required
            | Self::SortPair
            | Self::Table
            | Self::Schema
            | Self::QueryMenu
            | Self::Console
            | Self::Collation => return Self::group_folder_ink(dark),
            Self::Collection | Self::JsonFile => Accent::Cyan,
            Self::Foreign | Self::Index => Accent::Blue,
            Self::DefaultValue => Accent::Green,
            Self::Key | Self::Primary | Self::Keyspace | Self::RedisFile => Accent::Amber,
            Self::Ddl => Accent::Orange,
        };
        if dark && !selected {
            match self {
                Self::Primary | Self::Key => return rgb(0xf2c55c).into(),
                Self::Database
                | Self::Sessions
                | Self::DatabaseObjects
                | Self::ServerObjects
                | Self::QueryFiles
                | Self::SqlFile
                | Self::FolderOpen
                | Self::FolderClosed
                | Self::Index
                | Self::Foreign => {
                    return rgb(0x538af6).into();
                }
                _ => {}
            }
        }
        let mut ink = accent.ink(dark);
        if dark && selected {
            ink.l = (ink.l + 0.05).min(1.);
        }
        ink
    }

    pub(in crate::desktop) fn group_folder_ink(dark: bool) -> Hsla {
        rgb(if dark { 0xc3c5cb } else { 0x465570 }).into()
    }

    pub(in crate::desktop) fn disclosure(expanded: bool, dark: bool) -> gpui_kit::component::Icon {
        gpui_kit::component::Icon::empty()
            .path(if expanded {
                "explorer/collapse.svg"
            } else {
                "explorer/expand.svg"
            })
            .size(Self::SIZE)
            .text_color(Self::group_folder_ink(dark))
    }

    pub(in crate::desktop) fn menu_glyph(self, dark: bool) -> gpui_kit::component::Icon {
        gpui_kit::component::Icon::empty()
            .path(self.asset().0)
            .size(Self::SIZE)
            .text_color(self.ink(dark, false))
    }

    pub(in crate::desktop) fn glyph(self, dark: bool, selected: bool) -> AnyElement {
        let glyph = svg()
            .path(self.asset().0)
            .size(Self::SIZE)
            .text_color(self.ink(dark, selected));
        if let Some((base, _)) = self.base_layer() {
            return div()
                .relative()
                .size(Self::SIZE)
                .child(
                    svg()
                        .path(base)
                        .size(Self::SIZE)
                        .text_color(if self == Self::Sessions {
                            Self::VirtualViews.ink(dark, selected)
                        } else {
                            Self::group_folder_ink(dark)
                        }),
                )
                .children((self == Self::Primary).then(|| {
                    svg()
                        .path("explorer/column-accent.svg")
                        .size(Self::SIZE)
                        .absolute()
                        .top_0()
                        .left_0()
                        .text_color(Self::Foreign.ink(dark, selected))
                }))
                .child(glyph.absolute().top_0().left_0())
                .into_any_element();
        }
        glyph.into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::ExplorerIcon;
    use gpui_kit::{DevicePixels, SvgRenderer, SvgSize, size};
    use std::sync::Arc;

    #[test]
    fn folder_badges_keep_their_footprint_and_clearance_at_both_scales() {
        let renderer = SvgRenderer::new(Arc::new(()));

        for scale in [1, 2] {
            let dimension = 16 * scale;
            for (icon, left, top) in [
                (ExplorerIcon::DatabaseObjects, 7, 7),
                (ExplorerIcon::ServerObjects, 7, 8),
                (ExplorerIcon::QueryFiles, 9, 8),
                (ExplorerIcon::Filegroup, 7, 7),
            ] {
                let folder = alpha_mask(&renderer, icon.base_layer().unwrap().1, dimension);
                let badge = alpha_mask(&renderer, icon.asset().1, dimension);
                assert_eq!(
                    outline_bounds(&folder, dimension),
                    [0, scale, 14 * scale, 13 * scale],
                    "{icon:?} folder at {scale}×"
                );
                assert_eq!(
                    outline_bounds(&badge, dimension),
                    [left * scale, top * scale, 15 * scale, 15 * scale],
                    "{icon:?} at {scale}×"
                );
                let straight_edge = folder[6 * scale * dimension];
                assert!(
                    straight_edge >= 208 && (scale == 2 || straight_edge <= 239),
                    "{icon:?} folder edge is too thin or thick at {scale}×: {straight_edge}"
                );
                assert!(
                    folder
                        .iter()
                        .zip(&badge)
                        .all(|(&base, &badge)| base == 0 || badge == 0),
                    "{icon:?} overlaps its folder at {scale}×"
                );
                assert!(
                    folder[(top - 1) * scale * dimension + 6 * scale] > 0,
                    "{icon:?} loses its folder shoulder at {scale}×"
                );
                assert!(
                    folder[(top + 1) * scale * dimension + (left + 1) * scale] == 0,
                    "{icon:?} does not cut its badge silhouette out of the folder at {scale}×"
                );
            }
        }
    }

    #[test]
    fn sql_file_has_a_separate_document_and_database_badge() {
        let renderer = SvgRenderer::new(Arc::new(()));

        for scale in [1, 2] {
            let dimension = 16 * scale;
            let sheet = alpha_mask(
                &renderer,
                ExplorerIcon::SqlFile.base_layer().unwrap().1,
                dimension,
            );
            let badge = alpha_mask(&renderer, ExplorerIcon::SqlFile.asset().1, dimension);
            assert!(sheet[4 * scale * dimension + 8 * scale] > 0);
            // The upper curve covers one extra device pixel at 2×.
            assert_eq!(
                outline_bounds(&badge, dimension),
                [8 * scale, 7 * scale + 1, 15 * scale, 15 * scale]
            );
            assert!(
                sheet
                    .iter()
                    .zip(&badge)
                    .all(|(&base, &badge)| base == 0 || badge == 0),
                "SQL database badge overlaps the sheet at {scale}×"
            );
        }
    }

    fn alpha_mask(renderer: &SvgRenderer, asset: &[u8], dimension: usize) -> Vec<u8> {
        let svg = renderer.parse_svg(asset).unwrap();
        let pixels = DevicePixels(dimension as i32);
        let image = renderer
            .render_parsed(&svg, SvgSize::ExactSize(size(pixels, pixels)))
            .unwrap();
        let (pixels, _) = image.as_bytes(0).unwrap().as_chunks::<4>();
        pixels.iter().map(|pixel| pixel[3]).collect()
    }

    fn outline_bounds(mask: &[u8], width: usize) -> [usize; 4] {
        let mut bounds = [width, width, 0, 0];
        for (index, _) in mask.iter().enumerate().filter(|(_, alpha)| **alpha >= 128) {
            let x = index % width;
            let y = index / width;
            bounds[0] = bounds[0].min(x);
            bounds[1] = bounds[1].min(y);
            bounds[2] = bounds[2].max(x + 1);
            bounds[3] = bounds[3].max(y + 1);
        }
        bounds
    }
}
