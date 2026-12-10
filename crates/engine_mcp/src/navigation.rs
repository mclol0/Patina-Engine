//! Bounded, read-only route query over the same authored grid used by games.
use crate::session::ToolResult;
use engine_nav::{Cell, NavQuery, Search, SearchStatus};
use engine_scene::{SceneDocument, navigation::SceneNav};
use serde::Deserialize;
use serde_json::{Value, json};

pub(crate) const MAX_EXPANSIONS: u16 = 8192;
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Request {
    from: Cell,
    to: Cell,
    max_expansions: Option<u16>,
}

pub(crate) fn path(doc: &SceneDocument, args: Value) -> ToolResult {
    let err = |code: &str, message: String, path: &str, hint: &str| json!({"code":code,"message":message,"path":path,"hint":hint});
    let query: Request = serde_json::from_value(args).map_err(|e| {
        err(
            "invalid_arguments",
            e.to_string(),
            "arguments",
            "Supply signed [x,y] cells for from and to.",
        )
    })?;
    let max = query.max_expansions.unwrap_or(1024);
    if !(1..=MAX_EXPANSIONS).contains(&max) {
        return Err(err(
            "invalid_budget",
            format!("max_expansions must be in 1..={MAX_EXPANSIONS}"),
            "max_expansions",
            "Use a smaller bounded request.",
        ));
    }
    let bad_source = |message| {
        err(
            "invalid_navigation",
            message,
            "scene.properties.navigation",
            "Inspect scene_properties and its layer names, bounds and links.",
        )
    };
    let source = SceneNav::from_document(doc).map_err(bad_source)?;
    let grid = source.build().map_err(bad_source)?;
    let traversal = source.traversal();
    // A new clearance chunk can sample a (16 + 2r)^2 halo. Keep the worst-case work
    // of even a disconnected, large-radius map bounded for this synchronous read tool.
    let halo = 16 + 2 * u64::from(traversal.radius);
    if traversal.radius > 0 && u64::from(max) * halo * halo > 16 * 1024 * 1024 {
        return Err(err(
            "invalid_budget",
            "clearance radius and work budget exceed the synchronous query limit".into(),
            "max_expansions",
            "Retry with fewer expansions or a smaller authored agent radius.",
        ));
    }
    let mut search = Search::new(
        &grid,
        NavQuery {
            start: query.from,
            goal: query.to,
            traversal: traversal.clone(),
        },
    );
    let mut response = match search.advance(&grid, u32::from(max)) {
        SearchStatus::Found(path) => {
            json!({"status":"found","cost":path.cost.to_string(),"steps":path.steps})
        }
        SearchStatus::NoPath => json!({"status":"no_path"}),
        SearchStatus::Pending => json!({"status":"budget_exhausted"}),
    };
    response["expansions"] = json!(search.last_expansions());
    Ok(response)
}
