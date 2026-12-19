mod type_cell;
pub(super) use type_cell::init;

use super::{Review, code_block, structure_notice};
use crate::desktop::chrome::command;
use crate::desktop::demo::{
    Action, MAX_COLUMNS, object_types, relational,
    structure::{
        ColumnSnapshot, Draft, Error, FieldDraft, KeyType, NAME_BYTES, Plan, Target, VALUE_BYTES,
    },
};
use crate::desktop::profile::Engine;
use gpui_kit::assets::IconName as Glyph;
use gpui_kit::component::{
    ActiveTheme, Disableable, Icon, IndexPath, Sizable,
    button::{Button, ButtonVariants},
    checkbox::Checkbox,
    input::{IndentInline, Input, InputEvent, InputState, OutdentInline},
    label::Label,
    select::{Select, SelectState},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::*;
use type_cell::{TypeCell, TypeCellEvent};

struct DraftInput {
    entity: Entity<InputState>,
    _changes: Subscription,
}

impl DraftInput {
    fn new(initial: &str, limit: usize, window: &mut Window, cx: &mut Context<Review>) -> Self {
        Self::build(initial, limit, "", None, window, cx)
    }

    fn build(
        initial: &str,
        limit: usize,
        placeholder: &'static str,
        column: Option<usize>,
        window: &mut Window,
        cx: &mut Context<Review>,
    ) -> Self {
        let entity = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(placeholder)
                .validate(move |text, _| text.len() <= limit)
                .default_value(initial)
        });
        let changes =
            cx.subscribe_in(
                &entity,
                window,
                move |review, _, event, window, cx| match event {
                    InputEvent::Change => {
                        if let Some(id) = column {
                            review
                                .structure
                                .start_entry(id, review.target.engine, window, cx);
                        }
                        review.review_attempted = false;
                        cx.notify();
                    }
                    InputEvent::PressEnter {
                        secondary: false,
                        shift: false,
                    } => {
                        if let Some(id) = column {
                            review.structure.open_column_type(id, window, cx);
                        }
                    }
                    _ => {}
                },
            );
        Self {
            entity,
            _changes: changes,
        }
    }

    fn text(&self, cx: &App) -> String {
        self.entity.read(cx).value().to_string()
    }

    fn input(&self, label: impl Into<SharedString>) -> Input {
        Input::new(&self.entity).small().aria_label(label)
    }

    fn field(&self, label: &'static str) -> Div {
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(Label::new(label))
            .child(self.input(label))
    }
}

type TypeSelect = Entity<SelectState<Vec<&'static str>>>;

fn type_select(
    options: Vec<&'static str>,
    default: usize,
    window: &mut Window,
    cx: &mut Context<Review>,
) -> (TypeSelect, Subscription) {
    let select =
        cx.new(|cx| SelectState::new(options, Some(IndexPath::default().row(default)), window, cx));
    let changes = cx.observe(&select, |_, _, cx| cx.notify());
    (select, changes)
}

enum ColumnType {
    Text(Entity<TypeCell>),
    Picker(TypeSelect),
}

impl ColumnType {
    fn value(&self, cx: &App) -> Option<&'static str> {
        match self {
            Self::Text(cell) => cell.read(cx).value(cx),
            Self::Picker(select) => select.read(cx).selected_value().copied(),
        }
    }
}

struct Column {
    id: usize,
    name: DraftInput,
    kind: ColumnType,
    _type_changes: Subscription,
    required: bool,
    fill: Option<DraftInput>,
    entry: bool,
}

fn definition_columns(columns: &[Column]) -> impl Iterator<Item = &Column> {
    columns.iter().take_while(|column| !column.entry)
}

pub(super) struct StructureEditor {
    form: Form,
    original_columns: Option<ColumnSnapshot>,
}

enum Form {
    Database {
        name: DraftInput,
        first_collection: Option<DraftInput>,
    },
    Fields {
        name: Option<DraftInput>,
        columns: Vec<Column>,
        next_id: usize,
    },
    Key {
        name: DraftInput,
        picker: TypeSelect,
        _type_changes: Subscription,
        field: DraftInput,
        score: DraftInput,
        value: DraftInput,
    },
    Drop,
}

impl StructureEditor {
    pub(super) fn new(
        action: Action,
        engine: Engine,
        original_columns: Option<ColumnSnapshot>,
        window: &mut Window,
        cx: &mut Context<Review>,
    ) -> Self {
        let form = match action {
            Action::Namespace => Form::Database {
                name: DraftInput::new("sample_archive", NAME_BYTES, window, cx),
                first_collection: (engine == Engine::Mongo)
                    .then(|| DraftInput::new("records", NAME_BYTES, window, cx)),
            },
            Action::Create if engine == Engine::Redis => {
                let (picker, changes) = type_select(
                    KeyType::ALL.iter().map(|kind| kind.label()).collect(),
                    0,
                    window,
                    cx,
                );
                Form::Key {
                    name: DraftInput::new("demo:archive", NAME_BYTES, window, cx),
                    picker,
                    _type_changes: changes,
                    field: DraftInput::new("message", VALUE_BYTES, window, cx),
                    score: DraftInput::new("1", 32, window, cx),
                    value: DraftInput::new("Hello from Redis", VALUE_BYTES, window, cx),
                }
            }
            Action::Create | Action::AddField => {
                let create = action == Action::Create;
                let is_definition = relational(engine);
                let name = create.then(|| {
                    if is_definition {
                        DraftInput::build("", NAME_BYTES, "Enter the table name", None, window, cx)
                    } else {
                        DraftInput::new("sample_archive", NAME_BYTES, window, cx)
                    }
                });
                let mut columns = Vec::new();
                if let Some(snapshot) = &original_columns {
                    for (id, field) in snapshot.fields.iter().enumerate() {
                        columns.push(Self::column(
                            id,
                            engine,
                            Some(&field.name),
                            Some(field),
                            window,
                            cx,
                        ));
                    }
                } else if create || !is_definition {
                    let initial = match (create, engine) {
                        (false, _) => "status",
                        (true, Engine::Mongo) => "name",
                        _ => "id",
                    };
                    columns.push(Self::column(0, engine, Some(initial), None, window, cx));
                }
                let mut next_id = columns.len();
                if is_definition {
                    Self::append_entry(&mut columns, &mut next_id, engine, window, cx);
                }
                Form::Fields {
                    name,
                    columns,
                    next_id,
                }
            }
            Action::Drop => Form::Drop,
            _ => unreachable!("Only structural actions open the structure editor"),
        };
        Self {
            form,
            original_columns,
        }
    }

    fn column(
        id: usize,
        engine: Engine,
        name: Option<&str>,
        original: Option<&FieldDraft>,
        window: &mut Window,
        cx: &mut Context<Review>,
    ) -> Column {
        let is_definition = relational(engine);
        let entry = name.is_none();
        let (kind, changes) = if is_definition {
            let initial = original
                .map(|field| field.kind)
                .or_else(|| (!entry).then(|| object_types(engine)[0]));
            let cell = cx.new(|cx| TypeCell::new(engine, initial, window, cx));
            let changes =
                cx.subscribe_in(
                    &cell,
                    window,
                    move |review, _, event, window, cx| match event {
                        TypeCellEvent::Changed => {
                            review.structure.start_entry(id, engine, window, cx);
                            review.review_attempted = false;
                            cx.notify();
                        }
                        TypeCellEvent::Advance => {
                            if let Some(input) = review.structure.next_blank_name(id, cx) {
                                input.read(cx).focus_handle(cx).focus(window, cx);
                                cx.notify();
                            } else {
                                window.focus_next(cx);
                            }
                        }
                    },
                );
            (ColumnType::Text(cell), changes)
        } else {
            let (select, changes) = type_select(object_types(engine).to_vec(), 0, window, cx);
            (ColumnType::Picker(select), changes)
        };
        Column {
            id,
            name: DraftInput::build(
                name.unwrap_or_default(),
                NAME_BYTES,
                if is_definition { "Column name" } else { "" },
                is_definition.then_some(id),
                window,
                cx,
            ),
            kind,
            _type_changes: changes,
            required: original.is_some_and(|field| field.required),
            fill: None,
            entry,
        }
    }

    fn key_type(picker: &TypeSelect, cx: &App) -> Option<KeyType> {
        let label = picker.read(cx).selected_value()?;
        KeyType::ALL.into_iter().find(|kind| kind.label() == *label)
    }

    pub(super) fn first_input(&self) -> Option<&Entity<InputState>> {
        match &self.form {
            Form::Database { name, .. } | Form::Key { name, .. } => Some(&name.entity),
            Form::Fields { name, columns, .. } => name
                .as_ref()
                .or_else(|| {
                    columns
                        .last()
                        .filter(|column| column.entry)
                        .map(|column| &column.name)
                })
                .or_else(|| columns.first().map(|column| &column.name))
                .map(|name| &name.entity),
            Form::Drop => None,
        }
    }

    pub(super) fn prepare(&self, target: &Target, cx: &App) -> Result<Plan, Error> {
        self.draft(cx)?.prepare(target)
    }

    pub(super) fn live_create_plan(
        &self,
        engine: Engine,
        namespace: Option<&str>,
        cx: &App,
    ) -> Result<crate::desktop::live_catalog::create_plan::CreatePlan, &'static str> {
        let Ok(Draft::Create { name, fields }) = self.draft(cx) else {
            return Err("Enter the table name, column names, and data types before review.");
        };
        let columns = fields
            .into_iter()
            .map(|field| (field.name, field.kind.to_owned(), field.required))
            .collect::<Vec<_>>();
        crate::desktop::live_catalog::create_plan::CreatePlan::table(
            engine, namespace, &name, &columns,
        )
        .map_err(|error| error.message())
    }

    fn draft(&self, cx: &App) -> Result<Draft, Error> {
        Ok(match &self.form {
            Form::Database {
                name,
                first_collection,
            } => Draft::Database {
                name: name.text(cx),
                first_collection: first_collection
                    .as_ref()
                    .map_or_else(String::new, |field| field.text(cx)),
            },
            Form::Fields { name, columns, .. } => {
                let fields = definition_columns(columns)
                    .map(|column| {
                        Ok(FieldDraft {
                            name: column.name.text(cx),
                            kind: column.kind.value(cx).ok_or(Error::FieldType)?,
                            required: column.required,
                        })
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                match name {
                    Some(name) => Draft::Create {
                        name: name.text(cx),
                        fields,
                    },
                    None if let Some(original) = &self.original_columns => Draft::EditColumns {
                        original: original.clone(),
                        fill: definition_columns(columns)
                            .map(|column| {
                                column
                                    .fill
                                    .as_ref()
                                    .map(|input| input.text(cx))
                                    .filter(|value| !value.is_empty())
                            })
                            .collect(),
                        fields,
                    },
                    None if fields.is_empty() => return Err(Error::MissingColumnName),
                    None => Draft::AddFields(fields),
                }
            }
            Form::Key {
                name,
                picker,
                field,
                score,
                value,
                ..
            } => {
                let kind = Self::key_type(picker, cx).ok_or(Error::FieldType)?;
                let detail = match kind {
                    KeyType::Hash | KeyType::Stream => field.text(cx),
                    KeyType::SortedSet => score.text(cx),
                    _ => String::new(),
                };
                Draft::CreateKey {
                    name: name.text(cx),
                    kind,
                    detail,
                    value: value.text(cx),
                }
            }
            Form::Drop => Draft::Drop,
        })
    }

    pub(super) fn definition_dirty(&self, engine: Engine, cx: &App) -> bool {
        let Form::Fields { name, columns, .. } = &self.form else {
            return false;
        };
        let mut actual = definition_columns(columns);
        if let Some(original) = &self.original_columns {
            return definition_columns(columns).count() != original.fields.len()
                || actual.zip(&original.fields).any(|(column, field)| {
                    column.name.text(cx) != field.name
                        || column.kind.value(cx) != Some(field.kind)
                        || column.required != field.required
                });
        }
        let Some(name) = name else {
            return actual.next().is_some();
        };
        !name.text(cx).is_empty()
            || actual.next().is_none_or(|first| {
                first.name.text(cx) != "id"
                    || matches!(&first.kind, ColumnType::Text(kind) if
                        kind.read(cx).text(cx) != object_types(engine)[0])
                    || first.required
            })
            || actual.next().is_some()
    }

    fn has_partial_type(&self, cx: &App) -> bool {
        matches!(&self.form, Form::Fields { columns, .. } if definition_columns(columns).any(|column| {
            matches!(&column.kind, ColumnType::Text(cell) if cell.read(cx).value(cx).is_none() && cell.read(cx).is_partial(cx))
        }))
    }

    fn definition_grid(&self, target: &Target, window: &Window, cx: &Context<Review>) -> Div {
        let Form::Fields { name, columns, .. } = &self.form else {
            unreachable!("Only relational definitions use the grid");
        };
        let adding = name.is_none();
        let existing_count = self
            .original_columns
            .as_ref()
            .map_or(0, |snapshot| snapshot.fields.len());
        let theme = cx.theme();
        let actual_count = definition_columns(columns).count();
        let cell = || {
            div()
                .flex()
                .items_center()
                .h_full()
                .min_w_0()
                .border_r_1()
                .border_color(theme.border)
        };
        let gutter = || {
            cell()
                .w(px(36.))
                .flex_shrink_0()
                .justify_end()
                .pr_2()
                .font_family(theme.mono_font_family.clone())
                .text_color(theme.muted_foreground)
        };
        let nulls = || cell().w(px(84.)).flex_shrink_0().justify_center();
        let actions = || div().w(px(30.)).flex_shrink_0().flex().justify_center();
        let row = || {
            div()
                .flex()
                .items_center()
                .h(px(28.))
                .border_b_1()
                .border_color(theme.border)
        };
        div()
            .flex()
            .flex_col()
            .gap_3()
            .child(match name {
                Some(name) => div()
                    .w_full()
                    .flex()
                    .flex_col()
                    .gap_1p5()
                    .child(Label::new("Table name").font_weight(FontWeight::SEMIBOLD))
                    .child(
                        Input::new(&name.entity)
                            .aria_label("Table name")
                            .h(px(34.))
                            .px(px(10.))
                            .gap_2()
                            .rounded_md()
                            .bg(theme.table_even)
                            .prefix(
                                Icon::new(Glyph::Table)
                                    .size(px(15.))
                                    .text_color(theme.muted_foreground),
                            ),
                    ),
                None => div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(target.object().to_owned()),
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .border_1()
                    .border_color(theme.border)
                    .child(
                        row()
                            .text_size(px(12.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .bg(theme.table_head)
                            .text_color(theme.table_head_foreground)
                            .child(gutter().child("#"))
                            .child(cell().flex_1().child(div().px_2().child("Column name")))
                            .child(cell().flex_1().child(div().px_2().child("Data type")))
                            .child(nulls().child("Allow nulls"))
                            .child(actions()),
                    )
                    .children(columns.iter().enumerate().map(|(position, column)| {
                        let id = column.id;
                        let existing = position < existing_count;
                        let id_column = position == 0 && (!adding || existing);
                        let locked_type = existing && id_column;
                        let ColumnType::Text(kind) = &column.kind else {
                            unreachable!()
                        };
                        let name_focus = column.name.entity.read(cx).focus_handle(cx);
                        row()
                            .id(("definition-row", id))
                            .text_size(px(12.))
                            .when(position + 1 == columns.len(), |row| row.border_b_0())
                            .when(position % 2 == 1 || column.entry, |row| {
                                row.bg(theme.table_even)
                            })
                            .child(gutter().child(if column.entry {
                                "+".to_owned()
                            } else {
                                (position + 1).to_string()
                            }))
                            .child(
                                cell()
                                    .id("definition-column-name")
                                    .relative()
                                    .flex_1()
                                    .capture_action(cx.listener(
                                        move |review, _: &IndentInline, window, cx| {
                                            if review.structure.open_column_type(id, window, cx) {
                                                cx.stop_propagation();
                                            }
                                        },
                                    ))
                                    .when_some(
                                        columns[..position]
                                            .last()
                                            .filter(|_| !(existing_count > 0 && position == 1)),
                                        |cell, previous| {
                                            let ColumnType::Text(previous_type) = &previous.kind
                                            else {
                                                unreachable!()
                                            };
                                            let previous_type = previous_type.clone();
                                            let name = column.name.entity.clone();
                                            cell.capture_action(cx.listener(
                                                move |_, _: &OutdentInline, window, cx| {
                                                    if name.read(cx).value().trim().is_empty() {
                                                        previous_type.update(cx, |cell, cx| {
                                                            cell.focus_and_open(window, cx);
                                                        });
                                                        cx.stop_propagation();
                                                        cx.notify();
                                                    }
                                                },
                                            ))
                                        },
                                    )
                                    .when(name_focus.is_focused(window), |cell| {
                                        cell.bg(theme.tab_active).child(cell_focus(cx))
                                    })
                                    .child(div().size_full().px_2().child(inline_input(
                                        &column.name.entity,
                                        format!("Column name {}", position + 1),
                                        cx,
                                    ))),
                            )
                            .child(if locked_type {
                                cell().flex_1().child(
                                    Label::new(kind.read(cx).text(cx))
                                        .px_2()
                                        .font_family(theme.mono_font_family.clone())
                                        .text_color(theme.muted_foreground),
                                )
                            } else {
                                cell().flex_1().child(kind.clone())
                            })
                            .child(nulls().when(!column.entry, |cell| {
                                cell.child(
                                    Checkbox::new(("allow-null", id))
                                        .small()
                                        .checked(!id_column && !column.required)
                                        .disabled(
                                            id_column || adding && self.original_columns.is_none(),
                                        )
                                        .accessibility_label(format!(
                                            "Allow nulls for column {}",
                                            position + 1
                                        ))
                                        .on_change(cx.listener(
                                            move |view, checked: &bool, window, cx| {
                                                view.structure.set_definition_required(
                                                    id, !checked, window, cx,
                                                );
                                                view.review_attempted = false;
                                                cx.notify();
                                            },
                                        )),
                                )
                            }))
                            .child(actions().when(
                                !existing && !column.entry && (adding || actual_count > 1),
                                |cell| {
                                    cell.child(
                                        Button::new(("remove-definition-column", id))
                                            .xsmall()
                                            .ghost()
                                            .label("×")
                                            .accessibility_label(format!(
                                                "Remove column {}",
                                                position + 1
                                            ))
                                            .on_click(cx.listener(move |view, _, window, cx| {
                                                view.structure.remove_definition_field(
                                                    id,
                                                    view.target.engine,
                                                    window,
                                                    cx,
                                                );
                                                view.review_attempted = false;
                                                cx.notify();
                                            })),
                                    )
                                },
                            ))
                    })),
            )
    }

    fn append_entry(
        columns: &mut Vec<Column>,
        next_id: &mut usize,
        engine: Engine,
        window: &mut Window,
        cx: &mut Context<Review>,
    ) {
        if columns.len() < MAX_COLUMNS && columns.last().is_none_or(|column| !column.entry) {
            columns.push(Self::column(*next_id, engine, None, None, window, cx));
            *next_id += 1;
        }
    }

    fn start_entry(
        &mut self,
        id: usize,
        engine: Engine,
        window: &mut Window,
        cx: &mut Context<Review>,
    ) {
        let Form::Fields {
            columns, next_id, ..
        } = &mut self.form
        else {
            return;
        };
        let Some(column) = columns
            .last_mut()
            .filter(|column| column.id == id && column.entry)
        else {
            return;
        };
        let ColumnType::Text(kind) = &column.kind else {
            unreachable!()
        };
        if kind.read(cx).text(cx).is_empty() {
            if column.name.text(cx).is_empty() {
                return;
            }
            kind.update(cx, |cell, cx| cell.set_entry_default(window, cx));
        }
        column.entry = false;
        Self::append_entry(columns, next_id, engine, window, cx);
    }

    fn next_blank_name(&self, id: usize, cx: &App) -> Option<&Entity<InputState>> {
        let Form::Fields { columns, .. } = &self.form else {
            return None;
        };
        let current = columns.iter().position(|column| column.id == id)?;
        let next = next_blank_row(
            current,
            columns
                .iter()
                .map(|column| column.name.entity.read(cx).value()),
        )?;
        Some(&columns[next].name.entity)
    }

    fn open_column_type(&self, id: usize, window: &mut Window, cx: &mut Context<Review>) -> bool {
        if self.original_columns.is_some() && id == 0 {
            return false;
        }
        let Form::Fields { columns, .. } = &self.form else {
            return false;
        };
        let Some(Column {
            name,
            kind: ColumnType::Text(kind),
            ..
        }) = columns.iter().find(|column| column.id == id)
        else {
            return false;
        };
        if name.entity.read(cx).value().trim().is_empty() {
            return false;
        }
        kind.update(cx, |cell, cx| cell.focus_and_open(window, cx));
        cx.notify();
        true
    }

    fn remove_definition_field(
        &mut self,
        id: usize,
        engine: Engine,
        window: &mut Window,
        cx: &mut Context<Review>,
    ) {
        let Form::Fields {
            columns,
            next_id,
            name,
        } = &mut self.form
        else {
            return;
        };
        if name.is_some() && definition_columns(columns).count() <= 1 {
            return;
        }
        if self
            .original_columns
            .as_ref()
            .is_some_and(|snapshot| id < snapshot.fields.len())
        {
            return;
        }
        if let Some(index) = columns
            .iter()
            .position(|column| column.id == id && !column.entry)
        {
            columns.remove(index);
            Self::append_entry(columns, next_id, engine, window, cx);
            columns[index.min(columns.len() - 1)]
                .name
                .entity
                .read(cx)
                .focus_handle(cx)
                .focus(window, cx);
        }
    }

    fn add_field(&mut self, engine: Engine, window: &mut Window, cx: &mut Context<Review>) {
        if let Form::Fields {
            columns, next_id, ..
        } = &mut self.form
            && columns.len() < MAX_COLUMNS
        {
            let column = Self::column(*next_id, engine, Some(""), None, window, cx);
            let focus = column.name.entity.read(cx).focus_handle(cx);
            focus.focus(window, cx);
            columns.push(column);
            *next_id += 1;
            cx.notify();
        }
    }

    fn set_definition_required(
        &mut self,
        id: usize,
        required: bool,
        window: &mut Window,
        cx: &mut Context<Review>,
    ) {
        let Form::Fields { columns, .. } = &mut self.form else {
            return;
        };
        let Some((index, column)) = columns
            .iter_mut()
            .enumerate()
            .find(|(_, column)| column.id == id)
        else {
            return;
        };
        column.required = required;
        if required
            && column.fill.is_none()
            && self
                .original_columns
                .as_ref()
                .is_some_and(|original| original.needs_value(index))
        {
            column.fill = Some(DraftInput::new("", VALUE_BYTES, window, cx));
        }
    }

    fn fill_fields(&self, cx: &App) -> impl Iterator<Item = Div> + '_ {
        let Form::Fields { columns, .. } = &self.form else {
            return Vec::new().into_iter();
        };
        columns
            .iter()
            .filter_map(|column| {
                let input = column.fill.as_ref().filter(|_| column.required)?;
                let name = column.name.text(cx);
                Some(
                    div()
                        .flex()
                        .items_center()
                        .gap_3()
                        .flex_wrap()
                        .child(Label::new(format!("Fill empty values for {name}")))
                        .child(
                            Input::new(&input.entity)
                                .w(px(230.))
                                .aria_label(format!("Value for existing rows in {name}")),
                        ),
                )
            })
            .collect::<Vec<_>>()
            .into_iter()
    }

    fn update_field(&mut self, id: usize, required: Option<bool>) {
        if let Form::Fields { columns, .. } = &mut self.form {
            if let Some(required) = required {
                if let Some(column) = columns.iter_mut().find(|column| column.id == id) {
                    column.required = required;
                }
            } else if columns.len() > 1 {
                columns.retain(|column| column.id != id);
            }
        }
    }

    pub(super) fn render(&self, review: &Review, window: &Window, cx: &Context<Review>) -> Div {
        let Review {
            target,
            status_target,
            status_focus,
            review_focus,
            review_attempted,
            ..
        } = review;
        let engine = target.engine;
        if review.is_definition() {
            let invalid = self
                .draft(cx)
                .and_then(|draft| draft.preview_definition(target, None, *review_attempted))
                .err()
                .filter(|error| {
                    *review_attempted
                        || match error {
                            Error::MissingColumnName => false,
                            Error::FieldType => !self.has_partial_type(cx),
                            _ => true,
                        }
                });
            let invalid = invalid.filter(|_| review.live_create.is_none());
            return self
                .definition_grid(target, window, cx)
                .children(self.fill_fields(cx))
                .children(invalid.as_ref().map(|error| {
                    structure_notice(error, *status_target).render(
                        "definition-validation",
                        Some(status_focus),
                        cx,
                    )
                }))
                .child(
                    div().flex().justify_end().child(
                        command(
                            "save-definition",
                            if review.live_create.is_none() {
                                Glyph::Save
                            } else {
                                Glyph::ShieldCheck
                            },
                            if review.live_create.is_some() {
                                "Review create"
                            } else if review.action == Action::Create {
                                "Save table"
                            } else {
                                "Save columns"
                            },
                        )
                        .primary()
                        .track_focus(review_focus)
                        .on_click(cx.listener(|view, _, window, cx| {
                            view.save_definition(window, cx);
                        })),
                    ),
                );
        }
        let form = div().flex().flex_col().gap_2();
        let form = match &self.form {
            Form::Database {
                name,
                first_collection,
            } => form.child(name.field("Database name")).children(
                first_collection
                    .as_ref()
                    .map(|field| field.field("First collection")),
            ),
            Form::Fields { name, columns, .. } => {
                let (name_label, fields_label, add_label) = if engine == Engine::Mongo {
                    ("Collection name", "Fields and BSON types", "Add field")
                } else {
                    ("Table name", "Columns and types", "Add column")
                };
                form.child(match name {
                    Some(name) => name.field(name_label),
                    None => div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(target.object().to_owned()),
                })
                .child(Label::new(fields_label).font_weight(FontWeight::SEMIBOLD))
                .children(columns.iter().enumerate().map(|(index, column)| {
                    let id = column.id;
                    let ColumnType::Picker(kind) = &column.kind else {
                        unreachable!()
                    };
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(104.))
                                .child(column.name.input(format!("Name for field {}", index + 1))),
                        )
                        .child(
                            div().w(px(138.)).child(
                                Select::new(kind)
                                    .small()
                                    .accessibility_label(format!("Type for field {}", index + 1)),
                            ),
                        )
                        .when(relational(engine) && name.is_some() && index == 0, |row| {
                            row.child(Label::new("Row ID").text_color(cx.theme().muted_foreground))
                        })
                        .when(relational(engine) && name.is_some() && index > 0, |row| {
                            row.child(
                                Checkbox::new(("field-required", id))
                                    .small()
                                    .label("Required")
                                    .accessibility_label(format!("Required field {}", index + 1))
                                    .checked(column.required)
                                    .on_change(cx.listener(move |view, required: &bool, _, cx| {
                                        view.structure.update_field(id, Some(*required));
                                        cx.notify();
                                    })),
                            )
                        })
                        .child(
                            Button::new(("remove-field", id))
                                .small()
                                .ghost()
                                .label("×")
                                .accessibility_label(format!("Remove field {}", index + 1))
                                .disabled(columns.len() == 1)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.structure.update_field(id, None);
                                    cx.notify();
                                })),
                        )
                }))
                .child(
                    div().flex().child(
                        Button::new("add-field")
                            .small()
                            .outline()
                            .label(add_label)
                            .disabled(columns.len() >= MAX_COLUMNS)
                            .on_click(cx.listener(move |view, _, window, cx| {
                                view.structure.add_field(engine, window, cx);
                            })),
                    ),
                )
            }
            Form::Key {
                name,
                picker,
                field,
                score,
                value,
                ..
            } => {
                let kind = Self::key_type(picker, cx).unwrap_or(KeyType::String);
                form.child(name.field("Key name"))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap_1()
                            .child(Label::new("Key type"))
                            .child(Select::new(picker).small().accessibility_label("Key type")),
                    )
                    .when_some(kind.detail_label(), |form, label| {
                        form.child(if kind == KeyType::SortedSet {
                            score.field(label)
                        } else {
                            field.field(label)
                        })
                    })
                    .child(value.field(kind.value_label()))
            }
            Form::Drop => form
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(target.object().to_owned()),
                )
                .child(Label::new("Dropping an object removes its data.")),
        };

        let plan = self
            .draft(cx)
            .and_then(|draft| draft.preview_definition(target, None, *review_attempted));
        let can_review = plan.is_ok()
            || matches!(
                plan,
                Err(Error::MissingTableName | Error::MissingColumnName)
            );
        form.when(!matches!(plan, Ok(None)), |form| {
            form.child(Label::new("Proposed operation").font_weight(FontWeight::SEMIBOLD))
        })
        .children(match plan {
            Ok(None) => None,
            Ok(Some(plan)) => Some(code_block(&plan.text(), cx).into_any_element()),
            Err(error) => Some(
                structure_notice(&error, *status_target)
                    .render("structure-validation", Some(status_focus), cx)
                    .into_any_element(),
            ),
        })
        .child(
            div().flex().child(
                command("review-demo", Glyph::ShieldCheck, "Review changes")
                    .primary()
                    .track_focus(review_focus)
                    .disabled(!can_review)
                    .on_click(cx.listener(|view, _, window, cx| view.make_preview(window, cx))),
            ),
        )
    }
}

fn inline_input(input: &Entity<InputState>, label: impl Into<SharedString>, cx: &App) -> Input {
    Input::new(input)
        .appearance(false)
        .size_full()
        .p_0()
        .min_w_0()
        .font_family(cx.theme().mono_font_family.clone())
        .text_size(px(12.))
        .line_height(px(18.))
        .aria_label(label)
}

fn cell_focus(cx: &App) -> Div {
    div()
        .absolute()
        .inset_0()
        .border_1()
        .border_color(cx.theme().ring)
}

fn next_blank_row(current: usize, names: impl Iterator<Item = impl AsRef<str>>) -> Option<usize> {
    let first_next = current + 1;
    names
        .skip(first_next)
        .position(|name| name.as_ref().is_empty())
        .map(|offset| first_next + offset)
}

#[cfg(test)]
mod tests {
    use super::next_blank_row;

    #[test]
    fn tab_targets_the_first_blank_column_name_below_the_type_cell() {
        assert_eq!(
            next_blank_row(1, ["", "id", "name", "", ""].into_iter()),
            Some(3)
        );
        assert_eq!(next_blank_row(1, ["id", "", ""].into_iter()), Some(2));
        assert_eq!(next_blank_row(1, ["id", "name"].into_iter()), None);
    }
}
