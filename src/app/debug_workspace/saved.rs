use super::{Dock, Pane, Preset, Workspace};
use egui_dock::{Node, NodeIndex, Split, Tree};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const KEY: &str = "debug-layout-v1";

#[derive(Serialize, Deserialize)]
struct Saved {
    preset: Preset,
    layouts: [Option<Group>; 3],
}

#[derive(Serialize, Deserialize)]
enum Group {
    Tabs {
        tabs: Vec<Pane>,
        active: usize,
    },
    Split {
        horizontal: bool,
        fraction: f32,
        children: Box<[Self; 2]>,
    },
}

impl Group {
    fn capture(tree: &Tree<Pane>, index: NodeIndex) -> Option<Self> {
        match &tree[index] {
            Node::Empty => None,
            Node::Leaf(leaf) => Some(Self::Tabs {
                tabs: leaf.tabs.clone(),
                active: leaf.active.0,
            }),
            Node::Horizontal(split) | Node::Vertical(split) => Some(Self::Split {
                horizontal: matches!(tree[index], Node::Horizontal(_)),
                fraction: split.fraction,
                children: Box::new([
                    Self::capture(tree, index.left())?,
                    Self::capture(tree, index.right())?,
                ]),
            }),
        }
    }

    fn restore(self) -> Option<Dock> {
        let mut dock = Dock::new(vec![Pane::Source]);
        self.install(
            dock.main_surface_mut(),
            NodeIndex::root(),
            &mut HashSet::new(),
            0,
        )?;
        Some(dock)
    }

    fn install(
        self,
        tree: &mut Tree<Pane>,
        index: NodeIndex,
        seen: &mut HashSet<Pane>,
        depth: usize,
    ) -> Option<()> {
        if depth >= Pane::ALL.len() {
            return None;
        }
        match self {
            Self::Tabs { tabs, active } => {
                if active >= tabs.len() || !tabs.iter().all(|pane| seen.insert(*pane)) {
                    return None;
                }
                tree[index] = Node::leaf_with(tabs);
                tree.set_active_tab(index, active).ok()?;
            }
            Self::Split {
                horizontal,
                fraction,
                children,
            } => {
                if !(0.0..1.0).contains(&fraction) || fraction == 0.0 {
                    return None;
                }
                let split = if horizontal {
                    Split::Right
                } else {
                    Split::Below
                };
                let [a, b] = tree.split_tabs(index, split, fraction, vec![Pane::Source]);
                let [left, right] = *children;
                left.install(tree, a, seen, depth + 1)?;
                right.install(tree, b, seen, depth + 1)?;
            }
        }
        Some(())
    }
}

impl Workspace {
    pub(in crate::app) fn save(&self, storage: &mut dyn eframe::Storage) {
        let layouts = self.docks.each_ref().map(|dock| {
            let tree = dock.main_surface();
            tree.root_node()?;
            Group::capture(tree, NodeIndex::root())
        });
        eframe::set_value(
            storage,
            KEY,
            &Saved {
                preset: self.preset,
                layouts,
            },
        );
    }

    pub(in crate::app) fn load(&mut self, storage: &dyn eframe::Storage) {
        if let Some(saved) = eframe::get_value::<Saved>(storage, KEY) {
            self.preset = saved.preset;
            for (slot, layout) in self.docks.iter_mut().zip(saved.layouts) {
                if let Some(dock) = layout.and_then(Group::restore) {
                    *slot = dock;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Group, NodeIndex, Pane, Preset, Workspace};
    use crate::app::debug_workspace::Command;
    use egui_dock::{Split, TabInsert};

    #[test]
    fn layouts_keep_order_proportions_and_active_tabs_after_moves() {
        let mut workspace = Workspace::default();
        workspace.apply(Command::Move(Pane::Memory, Pane::Source, TabInsert::Append));
        workspace.apply(Command::Move(
            Pane::Breakpoints,
            Pane::Stack,
            TabInsert::Split(Split::Right),
        ));
        workspace.apply(Command::Reveal(Pane::Disassembly));
        workspace.apply(Command::Close(Pane::Stack));
        workspace.apply(Command::Reveal(Pane::Stack));
        for preset in [Preset::Lesson, Preset::Cpu, Preset::Kernel] {
            workspace.preset = preset;
            let group =
                Group::capture(workspace.dock().main_surface(), NodeIndex::root()).expect("layout");
            let json = serde_json::to_string(&group).expect("save");
            let restored = serde_json::from_str::<Group>(&json)
                .expect("parse")
                .restore()
                .expect("restore");
            let snapshot =
                Group::capture(restored.main_surface(), NodeIndex::root()).expect("layout");
            assert_eq!(serde_json::to_string(&snapshot).expect("save"), json);
        }
    }

    #[test]
    fn invalid_groups_are_rejected_before_rendering() {
        let leaf = || Group::Tabs {
            tabs: vec![Pane::Memory],
            active: 0,
        };
        for group in [
            Group::Tabs {
                tabs: vec![],
                active: 0,
            },
            Group::Tabs {
                tabs: vec![Pane::Stack],
                active: 1,
            },
            Group::Split {
                horizontal: false,
                fraction: 0.6,
                children: Box::new([leaf(), leaf()]),
            },
            Group::Split {
                horizontal: true,
                fraction: f32::NAN,
                children: Box::new([leaf(), leaf()]),
            },
        ] {
            assert!(group.restore().is_none());
        }
    }
}
