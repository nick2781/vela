use gale_config::{compose_documents, effective_preview, encode_yaml};
use gale_domain::{
    DiagnosticLevel, GaleError, ProfileDiagnostic, ProfileDocuments, ProfileEdit, ProfileSave,
    ProfileWorkspace,
};
use serde_json::Value;

pub(super) struct CompiledProfile {
    pub yaml: String,
    pub preview: String,
    pub hosts: String,
    pub diagnostics: Vec<ProfileDiagnostic>,
}

pub(super) fn compile(
    workspace: &ProfileWorkspace,
    injections: Value,
) -> Result<CompiledProfile, Vec<ProfileDiagnostic>> {
    let mut diagnostics = Vec::new();
    match compose_documents(
        &workspace.name,
        &workspace.documents,
        injections,
        &mut diagnostics,
    )
    .and_then(|value| {
        let hosts = value
            .get("hosts")
            .map_or_else(|| Ok(String::new()), encode_yaml)?;
        Ok((encode_yaml(&value)?, effective_preview(value)?, hosts))
    }) {
        Ok((yaml, preview, hosts)) => Ok(CompiledProfile {
            yaml,
            preview,
            hosts,
            diagnostics,
        }),
        Err(error) => {
            if !diagnostics
                .iter()
                .any(|entry| entry.level == DiagnosticLevel::Error)
            {
                diagnostics.push(error_entry(error));
            }
            Err(diagnostics)
        }
    }
}

pub(super) fn populate_preview(
    mut workspace: ProfileWorkspace,
    injections: Value,
) -> ProfileWorkspace {
    match compile(&workspace, injections) {
        Ok(compiled) => {
            workspace.effective = Some(compiled.preview);
            workspace.effective_hosts = Some(compiled.hosts);
            workspace.diagnostics = compiled.diagnostics;
        }
        Err(diagnostics) => workspace.diagnostics = diagnostics,
    }
    workspace
}

pub(super) fn apply_draft(
    workspace: &mut ProfileWorkspace,
    edit: &ProfileEdit,
) -> Result<(), GaleError> {
    if workspace.documents[edit.document] != edit.previous {
        return Err(GaleError::Unavailable(
            "profile source changed; reopen it to get the latest text".into(),
        ));
    }
    workspace.documents[edit.document].clone_from(&edit.source);
    Ok(())
}

pub(super) fn error_entry(error: GaleError) -> ProfileDiagnostic {
    ProfileDiagnostic {
        document: None,
        level: DiagnosticLevel::Error,
        position: None,
        message: error.to_string(),
    }
}

pub(super) fn rejected(diagnostics: Vec<ProfileDiagnostic>) -> ProfileSave {
    ProfileSave {
        diagnostics,
        ..Default::default()
    }
}

pub(super) fn demo_workspace(
    id: String,
    documents: ProfileDocuments,
) -> Result<ProfileWorkspace, GaleError> {
    if id != "demo" {
        return Err(GaleError::Configuration("unknown demo profile".into()));
    }
    Ok(ProfileWorkspace {
        id,
        name: "Vela Demo".into(),
        documents,
        effective: None,
        effective_hosts: None,
        diagnostics: Vec::new(),
    })
}
