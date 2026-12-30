//! Calendar/size/duplicate controls. All catalog and media I/O stays in the core worker.
use super::*;
use chrono::{Local, NaiveDate, TimeZone};
use focusview_library::{DuplicateOptions, PAGE_SIZE, UtcDateRange, suggest_dates};

pub(super) struct State {
    from: String,
    through: String,
    minimum: String,
    maximum: String,
    label: String,
    budget_gib: u32,
}
impl Default for State {
    fn default() -> Self {
        Self {
            from: String::new(),
            through: String::new(),
            minimum: String::new(),
            maximum: String::new(),
            label: String::new(),
            budget_gib: 64,
        }
    }
}
fn midnight(date: NaiveDate) -> Result<i64, String> {
    Local
        .from_local_datetime(&date.and_hms_opt(0, 0, 0).ok_or("Invalid calendar date")?)
        .latest()
        .map(|d| d.timestamp_millis())
        .ok_or("Local midnight is invalid or timezone information is unavailable.".into())
}
fn parse_date(text: &str) -> Result<Option<NaiveDate>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d")
        .map_err(|_| "Enter dates as YYYY-MM-DD.".to_owned())?;
    if date.format("%Y-%m-%d").to_string() != text {
        return Err("Enter dates as YYYY-MM-DD.".into());
    }
    Ok(Some(date))
}
fn bytes(text: &str) -> Result<Option<u64>, String> {
    if text.trim().is_empty() {
        Ok(None)
    } else {
        text.trim()
            .parse()
            .map(Some)
            .map_err(|_| "Size bounds must be whole nonnegative bytes.".into())
    }
}
impl LibraryPanel {
    fn queue_query(&mut self) {
        self.query_at = Some(Instant::now());
    }
    pub(super) fn find_duplicates(&mut self) {
        let options = DuplicateOptions {
            max_bytes: u64::from(self.organize.budget_gib) * 1024 * 1024 * 1024,
        };
        self.query_at = None;
        let query = Query {
            view_mode: ViewMode::Duplicates,
            favorite_keys: None,
            album: None,
            places_only: false,
            ..self.query.clone()
        };
        self.send(Command::FindDuplicates(query, options));
    }
    pub(super) fn page_controls(&mut self, ui: &mut Ui) {
        let Some(view) = &self.view else {
            return;
        };
        let (offset, count, matches) = (view.offset, view.entries.len(), view.matches);
        if offset == 0 && count == matches {
            return;
        }
        control_group(ui, |ui| {
            ui.label(format!(
                "Results {}–{} of {}",
                if matches == 0 { 0 } else { offset + 1 },
                offset + count,
                matches
            ));
            if ui
                .add_enabled(offset > 0, egui::Button::new("PREVIOUS PAGE"))
                .clicked()
            {
                self.query.offset = offset.saturating_sub(PAGE_SIZE);
                self.queue_query();
            }
            if ui
                .add_enabled(offset + count < matches, egui::Button::new("NEXT PAGE"))
                .clicked()
            {
                self.query.offset = offset + PAGE_SIZE;
                self.queue_query();
            }
        });
    }
    pub(super) fn organize_controls(&mut self, ui: &mut Ui) -> bool {
        let mut changed = false;
        if !self.query.text.trim().is_empty() {
            let suggestions =
                suggest_dates(&self.query.text, Local::now().date_naive(), 6).unwrap_or_default();
            if !suggestions.is_empty() {
                control_group(ui, |ui| {
                    ui.label("Filter dates:");
                    for suggestion in suggestions {
                        if ui.button(&suggestion.label).clicked() {
                            match UtcDateRange::from_calendar(
                                suggestion.from,
                                suggestion.through,
                                midnight,
                            ) {
                                Ok(range) => {
                                    self.query.dates = Some(range);
                                    self.organize.from = suggestion.from.to_string();
                                    self.organize.through = suggestion.through.to_string();
                                    self.organize.label = suggestion.label;
                                    self.query.text.clear();
                                    changed = true;
                                }
                                Err(e) => self.status = e,
                            }
                        }
                    }
                });
            }
        }
        if !self.organize.label.is_empty() {
            ui.label(format!("Date filter: {}", self.organize.label));
        }
        egui::CollapsingHeader::new("DATE / SIZE FILTERS").id_salt("library-date-size").show(ui,|ui| {
            ui.small("Dates use your local calendar and capture time when known, otherwise modified time. Blank bounds are open.");
            control_group(ui, |ui| {
                for (label,text,id) in [("From",&mut self.organize.from,"library-date-from"),("Through",&mut self.organize.through,"library-date-through")] {
                    let label=ui.label(label);ui.add(egui::TextEdit::singleline(text).id_salt(id).hint_text("YYYY-MM-DD").char_limit(10).desired_width(110.0)).labelled_by(label.id);
                }
            });
            control_group(ui, |ui| {
                for (label,text,id) in [("Minimum bytes",&mut self.organize.minimum,"library-size-min"),("Maximum bytes",&mut self.organize.maximum,"library-size-max")] {
                    let label=ui.label(label);ui.add(egui::TextEdit::singleline(text).id_salt(id).char_limit(20).desired_width(110.0)).labelled_by(label.id);
                }
            });
            control_group(ui, |ui| {
                if ui.button("APPLY FILTERS").clicked() {
                    let parsed=(|| {
                        let dates=UtcDateRange::from_bounds(parse_date(&self.organize.from)?,parse_date(&self.organize.through)?,midnight)?;
                        let (min,max)=(bytes(&self.organize.minimum)?,bytes(&self.organize.maximum)?);
                        if min.zip(max).is_some_and(|(a,b)|a>b){return Err("Minimum size must not exceed maximum size.".into());}
                        Ok::<_,String>((dates,min,max))
                    })();
                    match parsed {
                        Ok((dates,min,max))=>{
                            self.query.dates=dates;self.query.minimum_bytes=min;self.query.maximum_bytes=max;
                            self.organize.label=if dates.is_some(){format!("{} through {}",if self.organize.from.is_empty(){"any date"}else{&self.organize.from},if self.organize.through.is_empty(){"any date"}else{&self.organize.through})}else{String::new()}; changed=true;
                        }
                        Err(e)=>self.status=e,
                    }
                }
                if ui.button("CLEAR DATE / SIZE FILTERS").clicked() {
                    let budget=self.organize.budget_gib;self.organize=State::default();self.organize.budget_gib=budget;
                    self.query.dates=None;self.query.minimum_bytes=None;self.query.maximum_bytes=None;changed=true;
                }
            });
        });
        control_group(ui, |ui| {
            ui.add(
                egui::DragValue::new(&mut self.organize.budget_gib)
                    .range(1..=1024)
                    .prefix("Read budget ")
                    .suffix(" GiB"),
            );
        });
        if let Some(summary) = self.view.as_ref().and_then(|v| v.duplicates.as_ref()) {
            ui.small(format!("{} exact groups · {} matching files · {} / {} candidates hashed · {} skipped/changed · {} bytes read. Files stay unchanged.",summary.groups,summary.matching_files,summary.hashed,summary.candidates,summary.skipped,summary.bytes_read));
        }
        changed
    }
}
