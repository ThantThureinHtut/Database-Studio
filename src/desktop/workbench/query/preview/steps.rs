//! Keep read actions tied to the same source occurrences as the diagram.
//! No table names, SQL fragments or UI indices are used as a read plan.
use super::{Outline, data::Data};
use crate::desktop::{
    live_catalog::server_select::preview::select::Stage,
    tools::{Relationships, trace::Inspect},
};
use gpui_kit::{Context, Entity, Window};

#[derive(Clone)]
pub(super) struct Target {
    pub action: Inspect,
    pub step: usize,
    pub stage: Option<Stage>,
    pub label: String,
    pub left: Vec<usize>,
}

pub(super) fn targets(outline: &Outline) -> Vec<Target> {
    let mut targets = vec![];
    let Some(trace) = &outline.trace else {
        return targets;
    };
    for (id, block) in trace.blocks.iter().enumerate() {
        let step = trace.order.iter().position(|&key| key == id);
        if let (Some(query), Some(step)) = (block.query_id, step) {
            for (&index, &owner) in &trace.derived {
                if owner != id {
                    continue;
                }
                let name = &trace.sources[index].table;
                let title = outline.steps[step].title;
                let label = match title {
                    "Anchor" => "Anchor".to_owned(),
                    "Recursive step" => "First iteration".to_owned(),
                    "Input" => name.clone(),
                    _ if id == 0 => "Final result".to_owned(),
                    _ => format!("{title} · {name}"),
                };
                targets.push(Target {
                    action: Inspect::Output(index),
                    step,
                    stage: (id != 0).then_some(if block.member {
                        Stage::Member(query)
                    } else {
                        Stage::Query(query)
                    }),
                    label,
                    left: vec![],
                });
            }
        }
        for &(index, input) in &block.join_inputs {
            let Some(position) = block.sources.iter().position(|&i| i == index) else {
                continue;
            };
            let Some(step) = step.or_else(|| {
                outline
                    .steps
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| s.title.ends_with(" join"))
                    .nth(position.checked_sub(1)?)
                    .map(|(i, _)| i)
            }) else {
                continue;
            };
            let source = &trace.sources[index];
            let name = source.alias.as_ref().unwrap_or(&source.table);
            targets.push(Target {
                action: Inspect::Join(index),
                step,
                stage: Some(Stage::Join(input)),
                label: format!("JOIN · {name}"),
                left: block.sources[..position].to_vec(),
            });
        }
    }
    targets
}

pub(super) fn connect(
    view: &Entity<Relationships>,
    targets: &[Target],
    window: &mut Window,
    cx: &mut Context<Data>,
) {
    view.update(cx, |view, cx| {
        view.enable_inspection(targets.iter().map(|t| (t.action, t.left.clone())), cx);
    });
    let targets = targets.to_owned();
    cx.subscribe_in(view, window, move |data, _, action: &Inspect, w, cx| {
        if let Some(target) = targets.iter().find(|t| t.action == *action) {
            data.inspect(target, w, cx);
        }
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use super::super::{Engine, explain};
    use super::*;
    #[test]
    fn reusing_a_cte_keeps_its_output_separate_from_its_join() {
        let p = explain(
            Engine::Postgres,
            "WITH picked AS (SELECT id FROM orders)
            SELECT a.id FROM picked a JOIN picked b ON a.id=b.id",
        )
        .unwrap();
        let reads = targets(&p);
        let joined = reads
            .iter()
            .find(|t| t.stage == Some(Stage::Join(2)))
            .unwrap();
        let Inspect::Join(i) = joined.action else {
            panic!()
        };
        assert_eq!(joined.left.len(), 1);
        for source in [i, joined.left[0]] {
            assert!(
                reads.iter().any(
                    |r| r.action == Inspect::Output(source) && r.stage == Some(Stage::Query(0))
                )
            );
        }
        assert!(
            reads
                .iter()
                .any(|r| r.stage.is_none() && r.label == "Final result")
        );
    }

    #[test]
    fn ordinary_and_nested_joins_follow_the_correct_input_occurrence() {
        let p = explain(
            Engine::Mysql,
            "SELECT c.id FROM customers c JOIN orders o ON o.customer_id=c.id
             LEFT JOIN items i ON i.order_id=o.id WHERE c.id=1",
        )
        .unwrap();
        let steps = targets(&p);
        assert_eq!(
            steps.iter().map(|t| (t.step, t.stage)).collect::<Vec<_>>(),
            [(1, Some(Stage::Join(1))), (2, Some(Stage::Join(2)))]
        );
        let p = explain(
            Engine::SqlServer,
            "SELECT d.id FROM (SELECT id FROM orders UNION ALL SELECT id FROM orders) d
            LEFT JOIN customers c ON c.id=d.id",
        )
        .unwrap();
        let steps = targets(&p);
        for stage in [
            Stage::Member(1),
            Stage::Member(2),
            Stage::Query(1),
            Stage::Join(3),
        ] {
            assert!(steps.iter().any(|t| t.stage == Some(stage)));
        }
        let write = explain(Engine::Mysql, "DELETE FROM orders WHERE id=1").unwrap();
        assert!(targets(&write).is_empty());
    }
}
