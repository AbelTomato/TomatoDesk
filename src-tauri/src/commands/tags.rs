use tauri::State;

use crate::{
    domain::{Tag, TagWithCount},
    infrastructure::db::Database,
};

use super::{
    dto::{
        CreateTagInput, IdInput, MergeTagsInput, RenameTagInput, SetCaptureTagsInput, parse_input,
    },
    error::{CommandError, CommandResult},
};

pub(super) fn list_tags_in(database: &Database) -> CommandResult<Vec<Tag>> {
    database.tags().list().map_err(Into::into)
}

pub(super) fn list_tags_with_counts_in(database: &Database) -> CommandResult<Vec<TagWithCount>> {
    database.tags().list_with_counts().map_err(Into::into)
}

pub(super) fn create_tag_in(database: &Database, input: CreateTagInput) -> CommandResult<Tag> {
    let input = input.validate()?;
    database
        .tags()
        .create(&input.name, input.color.as_deref())
        .map_err(Into::into)
}

pub(super) fn set_capture_tags_in(
    database: &Database,
    input: SetCaptureTagsInput,
) -> CommandResult<Vec<Tag>> {
    let input = input.validate()?;
    if database
        .captures()
        .get(&input.capture_id)
        .map_err(CommandError::from)?
        .is_none()
    {
        return Err(CommandError::not_found("capture"));
    }
    for tag_id in &input.tag_ids {
        if database
            .tags()
            .get(tag_id)
            .map_err(CommandError::from)?
            .is_none()
        {
            return Err(CommandError::not_found("tag"));
        }
    }
    database
        .tags()
        .set_capture_tags(&input.capture_id, &input.tag_ids)
        .map_err(CommandError::from)?;
    database
        .tags()
        .for_capture(&input.capture_id)
        .map_err(Into::into)
}

pub(super) fn get_capture_tags_in(database: &Database, input: IdInput) -> CommandResult<Vec<Tag>> {
    let input = input.validate()?;
    if database
        .captures()
        .get(&input.id)
        .map_err(CommandError::from)?
        .is_none()
    {
        return Err(CommandError::not_found("capture"));
    }
    database.tags().for_capture(&input.id).map_err(Into::into)
}

pub(super) fn rename_tag_in(database: &Database, input: RenameTagInput) -> CommandResult<Tag> {
    let input = input.validate()?;
    database
        .tags()
        .rename(&input.id, &input.name)
        .map_err(Into::into)
}

pub(super) fn merge_tags_in(
    database: &Database,
    input: MergeTagsInput,
) -> CommandResult<Vec<TagWithCount>> {
    let input = input.validate()?;
    database
        .tags()
        .merge(&input.from_id, &input.to_id)
        .map_err(CommandError::from)?;
    database.tags().list_with_counts().map_err(Into::into)
}

pub(super) fn delete_tag_in(
    database: &Database,
    input: IdInput,
) -> CommandResult<Vec<TagWithCount>> {
    let input = input.validate()?;
    database
        .tags()
        .delete(&input.id)
        .map_err(CommandError::from)?;
    database.tags().list_with_counts().map_err(Into::into)
}

#[tauri::command]
pub fn list_tags(database: State<'_, Database>) -> CommandResult<Vec<Tag>> {
    list_tags_in(&database)
}

#[tauri::command]
pub fn list_tags_with_counts(database: State<'_, Database>) -> CommandResult<Vec<TagWithCount>> {
    list_tags_with_counts_in(&database)
}

#[tauri::command]
pub fn rename_tag(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Tag> {
    rename_tag_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn merge_tags(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Vec<TagWithCount>> {
    merge_tags_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn delete_tag(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Vec<TagWithCount>> {
    delete_tag_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn create_tag(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Tag> {
    create_tag_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn set_capture_tags(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Vec<Tag>> {
    set_capture_tags_in(&database, parse_input(input)?)
}

#[tauri::command]
pub fn get_capture_tags(
    database: State<'_, Database>,
    input: Option<serde_json::Value>,
) -> CommandResult<Vec<Tag>> {
    get_capture_tags_in(&database, parse_input(input)?)
}
