//! Explicit registration controls. Registry plans, ownership and rollback are
//! delegated to the independent package; opening this window performs no write.
use eframe::egui;
use focusview_associations::{Plan, Status};
#[derive(Default)]
pub struct Panel {
    pub visible: bool,
    status: Option<Status>,
    previous: Option<Plan>,
    message: String,
}
impl Panel {
    pub fn show(&mut self, ctx: &egui::Context) {
        if !self.visible {
            return;
        }
        let plan = std::env::current_exe()
            .map_err(|_| "Cannot locate this executable")
            .and_then(|path| {
                Plan::new(
                    &path,
                    crate::catalog::SUPPORTED_EXTENSIONS
                        .iter()
                        .map(|ext| format!(".{ext}")),
                )
                .map_err(|_| "Cannot prepare file-type registration")
            });
        let mut visible = self.visible;
        egui::Window::new("File types").open(&mut visible).default_width(540.).max_size(ctx.content_rect().size()-egui::vec2(24.,40.)).vscroll(true).show(ctx,|ui|{
            ui.label("Add this FocusView installation to Windows Open With and Default Apps.");
            ui.label("Windows controls which app opens each type. Registration here does not change your defaults.");
            ui.separator();
            match plan{
                Ok(ref plan)=>{
                    ui.label(format!("This executable: {}",plan.executable().display()));
                    ui.label(format!("Open command: {}",plan.command()));
                    ui.collapsing(format!("{} recognized extensions",plan.extensions().len()),|ui|{ui.label(plan.extensions().join("  "));ui.label("Some formats need optional installed Windows codecs.");});
                    ui.label(match self.status{None=>"Registration status has not been checked.",Some(Status::NotRegistered)=>"This FocusView copy is not registered.",Some(Status::RegisteredHere)=>"This copy is registered.",Some(Status::RegisteredElsewhere)=>"An existing or incomplete FocusView registration needs review. This copy will not overwrite it."});
                    #[cfg(windows)]ui.horizontal(|ui|{
                        if ui.button("Check status").clicked(){match focusview_associations::windows::status(plan){Ok(value)=>{self.status=Some(value);self.previous=focusview_associations::windows::previous_copy(plan).ok().flatten();},Err(error)=>self.message=format!("Cannot inspect registration: {error}")}}
                        if ui.button("Register Open With").clicked(){match focusview_associations::windows::register(plan){Ok(())=>{self.status=Some(Status::RegisteredHere);self.message="This FocusView copy is now available in Windows Open With. Choose defaults in Windows when you want to.".into();},Err(error)=>self.message=format!("Registration was not completed: {error}. Existing entries are preserved.")}}
                        if ui.add_enabled(self.status==Some(Status::RegisteredHere),egui::Button::new("Remove this registration")).clicked(){match focusview_associations::windows::unregister(plan){Ok(true)=>{self.status=Some(Status::NotRegistered);self.message="This copy's registration was removed.".into();},Ok(false)=>self.message="Registration ownership changed; nothing was removed.".into(),Err(error)=>self.message=format!("Could not remove registration: {error}")}}
                    });
                    #[cfg(windows)]if self.status==Some(Status::RegisteredElsewhere)&&let Some(previous)=self.previous.clone(){
                        ui.label(format!("Previous FocusView copy: {}",previous.executable().display()));
                        if ui.button("Use this copy instead").clicked(){match focusview_associations::windows::replace_registered(plan,&previous){Ok(())=>{self.status=Some(Status::RegisteredHere);self.previous=None;self.message="Registration now points to this FocusView copy. Windows defaults were not changed.".into();},Err(error)=>self.message=format!("Registration changed or could not be replaced: {error}")}}
                    }
                    #[cfg(windows)]if ui.button("Choose defaults in Windows…").clicked()&&let Err(error)=focusview_associations::windows::open_default_apps(){self.message=format!("Could not open Default Apps: {error}");}
                },Err(error)=>{ui.label(error);},
            }
            if !self.message.is_empty(){ui.separator();ui.label(&self.message);}
        });
        self.visible = visible;
    }
}
