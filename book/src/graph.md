# Shared Graphs (`shared-graph`)

Enable the `shared-graph` feature when your editable document reuses data in multiple places (for example, a shared material referenced by terrain and particle emitters, or repeated sub-expressions in a syntax tree). Equal nodes are stored and instantiated once.

```toml
bevy_composable_dragging = { version = "0.4", features = ["gradmesh", "shared-graph"] }
```

## Hash-Consed `Graph<N>`

Implement [`Node`] on your node type so it reports its child [`Id`]s and can rebuild itself over rewritten children. Inserting with [`Graph::intern`] deduplicates structurally equal nodes to the same `Id`:

```rust
use bevy_composable_dragging::graph::{Graph, Id, Node};

#[derive(Clone, PartialEq, Eq, Hash)]
enum Expr {
    Num(i64),
    Add(Id, Id),
}

impl Node for Expr {
    fn children(&self) -> Vec<Id> {
        match self {
            Expr::Num(_) => vec![],
            Expr::Add(a, b) => vec![*a, *b],
        }
    }

    fn with_children(&self, children: &[Id]) -> Self {
        match self {
            Expr::Num(n) => Expr::Num(*n),
            Expr::Add(..) => Expr::Add(children[0], children[1]),
        }
    }
}

let mut graph = Graph::new();
let two = graph.intern(Expr::Num(2));
let four = graph.intern(Expr::Add(two, two));

assert_eq!(graph.paths(four).len(), 3);      // root + two uses of `two`
assert_eq!(graph.reachable(&[four]), 2);     // only two distinct nodes stored
```

## Paths, Rewrites, and Compaction

- **Paths as drag identities:** Because equal nodes share one `Id`, identify each draggable *use* in a view by its child-index path from `Graph::paths(root)` (for example `[1, 0]`). Look up a path with `Graph::at(root, path)`.
- **Path replacement (`Graph::replace_at`):** Rebuilds only the ancestors along `path` through `intern`, automatically converging onto existing nodes whenever a change lands on something already in the graph.
- **Bottom-up rewrites (`Graph::rewrite`):** Memoizes by `Id`, so a shared subgraph is visited once regardless of how many paths reach it.
- **Reachability and cycle checks:** Query `graph.can_reach(from, target)` and `graph.would_create_cycle(parent, new_child)` when wiring directed edges in a DAG.
- **Compaction (`Graph::compact`):** Produces a fresh graph containing only nodes reachable from `roots` (note: old `Id`s and `Instances` caches do not carry across compaction).

## Asset Deduplication with `Instances<A>`

Use the `Instances<A>` Bevy resource to create at most one Bevy `Asset` (`Mesh`, material, etc.) per distinct graph `Id`:

```rust
use bevy::prelude::*;
use bevy_composable_dragging::graph::{Id, Instances};

fn resolve_material(
    id: Id,
    instances: &mut Instances<StandardMaterial>,
    materials: &mut Assets<StandardMaterial>,
    build: impl FnOnce() -> StandardMaterial,
) -> Handle<StandardMaterial> {
    instances.get_or_add(id, materials, build)
}
```

Equal nodes in the graph automatically share one Bevy asset handle, and rewriting a node to match an existing node reuses its existing handle without allocating a new asset.

## Memoizing Subtrees by `graph::Id`

`Id` implements `Into<u64>` (and exposes `Id::raw()`), so you can pass a subgraph root's `Id` directly into `ViewNode::with_memo_key` inside `View::push_subtree`:

```rust
use bevy_composable_dragging::{View, ViewNode, graph::Id};

fn push_cached_group<S>(view: &mut View<S>, name: String, graph_id: Id) {
    let root = ViewNode::group(name).with_memo_key(graph_id);
    view.push_subtree(root, |v| {
        // Untouched subgraphs keep the same `graph_id` and skip ECS diffing in O(1).
        let _ = v;
    });
}
```

## Examples

- Run `cargo run --example graspable_math --features gradmesh,shared-graph` for interactive drag rewrites over a shared expression graph.
- Run `cargo run --example memoized_mosaic --features gradmesh,shared-graph` to see `Graph<N>` + `View::push_subtree` skip untouched panels in O(1) with live visited/skipped counters.
