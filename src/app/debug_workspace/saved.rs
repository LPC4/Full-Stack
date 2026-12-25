use super::{Dock, Inspect, Pane, Preset, Workspace};
use egui_dock::{Node, NodeIndex, Split, Tree};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;

const KEY: &str = "debug-layout-v2";
const OLD_KEY: &str = "debug-layout-v1";

// The built-in arrangements of the version that saved under OLD_KEY.
fn old_layouts() -> [Dock; 3] {
    use Inspect::{Caches, CallStack, Cpu, Pipeline, Processes, Trace};
    use Pane::{Breakpoints, Disassembly, Inspector, Memory, Source, Stack, Timeline};
    [
        [
            vec![Source, Disassembly],
            vec![Memory, Stack],
            vec![Inspector(Cpu), Inspector(CallStack)],
            vec![Breakpoints, Timeline],
        ],
        [
            vec![Disassembly, Source],
            vec![Inspector(Pipeline), Memory],
            vec![Inspector(Cpu)],
            vec![Inspector(Caches), Breakpoints, Timeline],
        ],
        [
            vec![Inspector(Processes), Source],
            vec![Memory, Stack],
            vec![Inspector(Cpu), Inspector(CallStack)],
            vec![Inspector(Trace), Breakpoints, Timeline],
        ],
    ]
    .map(|groups| Preset::arrange(groups, 0.57))
}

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

    // Which tab is in front does not count: looking at a pane is not rearranging it.
    fn same_arrangement(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Tabs { tabs: a, .. }, Self::Tabs { tabs: b, .. }) => a == b,
            (
                Self::Split {
                    horizontal: a,
                    fraction: x,
                    children: left,
                },
                Self::Split {
                    horizontal: b,
                    fraction: y,
                    children: right,
                },
            ) => {
                a == b
                    && x == y
                    && left
                        .iter()
                        .zip(&**right)
                        .all(|(l, r)| l.same_arrangement(r))
            }
            _ => false,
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
        let saved = eframe::get_value(storage, KEY).or_else(|| {
            let mut saved: Saved = eframe::get_value(storage, OLD_KEY)?;
            for (layout, old) in saved.layouts.iter_mut().zip(old_layouts()) {
                let old = Group::capture(old.main_surface(), NodeIndex::root())?;
                layout.take_if(|layout| layout.same_arrangement(&old));
            }
            Some(saved)
        });
        if let Some(saved) = saved {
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
    use super::{Group, KEY, NodeIndex, OLD_KEY, Pane, Preset, Workspace, old_layouts};
    use crate::app::debug_workspace::Command;
    use crate::app::inspector::InspectorPane as Inspect;
    use egui_dock::{Split, TabInsert};
    use std::collections::HashMap;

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
        for preset in Preset::ALL {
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

    #[derive(Default)]
    struct Memory(HashMap<String, String>);

    impl eframe::Storage for Memory {
        fn get_string(&self, key: &str) -> Option<String> {
            self.0.get(key).cloned()
        }
        fn set_string(&mut self, key: &str, value: String) {
            self.0.insert(key.to_owned(), value);
        }
        fn remove_string(&mut self, key: &str) {
            self.0.remove(key);
        }
        fn flush(&mut self) {}
    }

    #[test]
    fn untouched_old_layouts_become_the_new_ones_and_customized_ones_stay() {
        let mut old = Workspace {
            docks: old_layouts(),
            ..Default::default()
        };
        old.apply(Command::Reveal(Pane::Disassembly));
        old.preset = Preset::Kernel;
        old.apply(Command::Close(Pane::Stack));
        old.preset = Preset::Default;
        let mut storage = Memory::default();
        old.save(&mut storage);
        let text = storage.0.remove(KEY).expect("saved");
        assert!(text.contains("preset:Default"), "{text}");
        let text = text.replace("preset:Default", "preset:Lesson");
        storage.0.insert(OLD_KEY.to_owned(), text);

        let mut new = Workspace::default();
        new.load(&storage);
        assert_eq!(new.preset, Preset::Default);
        assert!(new.visible(Pane::Terminal));
        new.preset = Preset::Kernel;
        assert!(new.dock().find_tab(&Pane::Stack).is_none());
        assert!(new.dock().find_tab(&Pane::Terminal).is_none());

        // The old arrangement stays once it is chosen in the new version.
        old.save(&mut storage);
        new.load(&storage);
        new.preset = Preset::Default;
        assert!(new.dock().find_tab(&Pane::Terminal).is_none());
    }

    #[test]
    fn a_reopened_pane_returns_to_its_own_group() {
        let mut workspace = Workspace::default();
        for (pane, neighbor) in [
            (Pane::Stack, Pane::Memory),
            (Pane::Terminal, Pane::Breakpoints),
            (
                Pane::Inspector(Inspect::Caches),
                Pane::Inspector(Inspect::Cpu),
            ),
        ] {
            workspace.apply(Command::Close(pane));
            workspace.apply(Command::Reveal(Pane::Source));
            workspace.apply(Command::Reveal(pane));
            let node = |pane| workspace.dock().find_tab(&pane).expect("open").node_path();
            assert!(node(pane) == node(neighbor), "{pane:?}");
            assert!(workspace.visible(pane));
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
