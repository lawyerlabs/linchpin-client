//! Capture the finalized native AccessKit update, after Craft has resolved parenting and names.
use serde_json::{Value, json};
use std::path::PathBuf;

struct Evidence {
    path: PathBuf,
    last_announcement: Option<String>,
}
impl egui::Plugin for Evidence {
    fn debug_name(&self) -> &'static str {
        "Native proof accessibility capture"
    }
    fn output_hook(&mut self, ctx: &egui::Context, output: &mut egui::FullOutput) {
        let Some(update) = &output.platform_output.accesskit_update else { return };
        for (_, node) in &update.nodes {
            if matches!(node.live(), Some(egui::accesskit::Live::Polite | egui::accesskit::Live::Assertive))
                && let Some(message) = node.value().or_else(|| node.label())
            {
                self.last_announcement = Some(message.to_owned());
            }
        }
        let nodes: Vec<_> = update
            .nodes
            .iter()
            .map(|(id, node)| {
                let rect = node.bounds().map(|r| [r.x0, r.y0, r.x1, r.y1]).unwrap_or_default();
                json!({"id":format!("{:?}",id),"node_id":id.0,"label":node.label(),"value":node.value(),
                "role":format!("{:?}",node.role()),"selected":node.is_selected(),"toggled":format!("{:?}",node.toggled()),"enabled":!node.is_disabled(),"focused":*id==update.focus,
                "live":format!("{:?}",node.live()),"read_only":node.is_read_only(),"hidden":node.is_hidden(),"rect":rect,
                "children":node.children().iter().map(|id|id.0).collect::<Vec<_>>(),
                "labelled_by":node.labelled_by().iter().map(|id|id.0).collect::<Vec<_>>()})
            })
            .collect();
        let mut record = ctx.data(|data| data.get_temp::<Value>(egui::Id::unique("native-proof-metadata"))).unwrap_or_else(|| json!({}));
        record["last_announcement"] = json!(self.last_announcement);
        record["nodes"] = json!(nodes);
        record["pixels_per_point"] = json!(ctx.pixels_per_point());
        record["window_points"] = json!(ctx.content_rect().width());
        record["window_height_points"] = json!(ctx.content_rect().height());
        record["finalized_tree"] = json!(true);
        // Readers must see one complete finalized frame, never a partially rewritten JSON file.
        let pending = self.path.with_extension("pending");
        if let Err(error) = std::fs::write(&pending, record.to_string()).and_then(|()| std::fs::rename(&pending, &self.path)) {
            eprintln!("Native evidence capture failed: {error}");
        }
    }
}

pub fn install(ctx: &egui::Context, path: PathBuf) {
    ctx.add_plugin(Evidence { path, last_announcement: None });
}

pub fn metadata(ctx: &egui::Context, value: Value) {
    ctx.data_mut(|data| data.insert_temp(egui::Id::unique("native-proof-metadata"), value));
}
