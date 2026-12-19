use crate::{egui, incidents::Race, lfm::LfmSession, theme::WARN};
#[derive(Default)]
pub struct Editor {
    from: i32,
    by: i32,
}

impl Editor {
    pub fn show(&mut self, ui: &mut egui::Ui, r: &mut Race, session: Option<&LfmSession>) -> bool {
        let mut dirty = false;
        if let Some(s) = session.filter(|s| s.race_id > 0) {
            if !r.entry.matches(s) {
                let label = format!("Link LFM {} · Split {}", s.race_id, s.split);
                if ui.button(label).on_hover_text("Use the loaded list for this session. Replacing a different list resets number corrections.").clicked(){dirty|=r.connect_list(s,true);*self=Self::default();}
            }
        }
        let Some((id, split)) = r.entry.key else {
            return dirty;
        };
        ui.collapsing(format!("Driver mapping · LFM {id} · Split {split} · {} corrections",r.entry.corrections.len()),|ui|{
 ui.label("Numbers match by default. Change only the LFM side. The replay and camera IDs stay unchanged.");
 ui.horizontal_wrapped(|ui|{
 ui.label("From replay #");
 self.from=self.from.max(1);
 ui.add(egui::DragValue::new(&mut self.from).range(1..=99999));
 ui.selectable_value(&mut self.by,-1,"LFM −1");
 ui.selectable_value(&mut self.by,1,"LFM +1");
 if ui.button("Reset to equal numbers").clicked(){r.entry.corrections.clear();self.by=0;dirty=true;}
 });
 let cars=r.car_numbers();
 if self.by!=0{
 ui.label("Preview · replaces corrections in this range");
 egui::ScrollArea::vertical().id_salt("shift").max_height(155.).show(ui,|ui|{
 for &n in cars.range(self.from..){
 let to=n.saturating_add(self.by);
 ui.label(format!("#{n} {} → #{to} {}",r.names.get(&n).map(String::as_str).unwrap_or(""),r.entry.names.get(&to).map(String::as_str).unwrap_or("missing")));
 }
 });
 match r.shifted(self.from,self.by){
 Ok(plan)=>{if ui.button("Apply shift").clicked(){r.entry.corrections=plan;self.by=0;dirty=true;}},
 Err(e)=>{ui.colored_label(WARN,e);}
 }
 if ui.button("Cancel preview").clicked(){self.by=0;}
 }
 for n in cars{
 ui.horizontal_wrapped(|ui|{
 ui.label(format!("Replay #{n} {}",r.names.get(&n).map(String::as_str).unwrap_or("")));
 let old=r.entry.report(n);let mut target=old;
 egui::ComboBox::from_id_salt(("lfm-map",n)).selected_text(format!("LFM #{old} {}",r.entry.name(n).unwrap_or("unmatched"))).show_ui(ui,|ui|{
 ui.selectable_value(&mut target,n,format!("Same number (#{n})"));
 for (&num,name) in &r.entry.names{ui.selectable_value(&mut target,num,format!("#{num} {name}"));}
 });
 if old!=target{r.entry.set(n,target);dirty=true;}
 });
 }
 });
        dirty
    }
}
