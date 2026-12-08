#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProfileDocument {
    Base,
    GlobalMerge,
    ProfileMerge,
    GlobalScript,
    ProfileScript,
    LocalHosts,
}

impl ProfileDocument {
    pub const ALL: [Self; 6] = [
        Self::Base,
        Self::GlobalMerge,
        Self::ProfileMerge,
        Self::GlobalScript,
        Self::ProfileScript,
        Self::LocalHosts,
    ];

    pub fn is_global(self) -> bool {
        matches!(
            self,
            Self::GlobalMerge | Self::GlobalScript | Self::LocalHosts
        )
    }

    pub fn is_script(self) -> bool {
        matches!(self, Self::GlobalScript | Self::ProfileScript)
    }
}

#[derive(Clone, Default)]
pub struct ProfileDocuments {
    pub base: String,
    pub global_merge: String,
    pub profile_merge: String,
    pub global_script: String,
    pub profile_script: String,
    pub local_hosts: String,
}

impl std::ops::Index<ProfileDocument> for ProfileDocuments {
    type Output = String;

    fn index(&self, document: ProfileDocument) -> &String {
        match document {
            ProfileDocument::Base => &self.base,
            ProfileDocument::GlobalMerge => &self.global_merge,
            ProfileDocument::ProfileMerge => &self.profile_merge,
            ProfileDocument::GlobalScript => &self.global_script,
            ProfileDocument::ProfileScript => &self.profile_script,
            ProfileDocument::LocalHosts => &self.local_hosts,
        }
    }
}

impl std::ops::IndexMut<ProfileDocument> for ProfileDocuments {
    fn index_mut(&mut self, document: ProfileDocument) -> &mut String {
        match document {
            ProfileDocument::Base => &mut self.base,
            ProfileDocument::GlobalMerge => &mut self.global_merge,
            ProfileDocument::ProfileMerge => &mut self.profile_merge,
            ProfileDocument::GlobalScript => &mut self.global_script,
            ProfileDocument::ProfileScript => &mut self.profile_script,
            ProfileDocument::LocalHosts => &mut self.local_hosts,
        }
    }
}

#[derive(Clone)]
pub struct ProfileEdit {
    pub id: String,
    pub document: ProfileDocument,
    pub previous: String,
    pub source: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiagnosticLevel {
    Info,
    Warning,
    Error,
}

pub struct ProfileDiagnostic {
    pub document: Option<ProfileDocument>,
    pub level: DiagnosticLevel,
    /// One-based source coordinates when reported by the parser.
    pub position: Option<(u32, u32)>,
    pub message: String,
}

pub struct ProfileWorkspace {
    pub id: String,
    pub name: String,
    pub documents: ProfileDocuments,
    /// Composed preview with the controller credential omitted.
    pub effective: Option<String>,
    pub effective_hosts: Option<String>,
    pub diagnostics: Vec<ProfileDiagnostic>,
}

#[derive(Default)]
pub struct ProfileSave {
    /// Populated only when validation and persistence succeeded.
    pub effective: Option<String>,
    pub effective_hosts: Option<String>,
    pub diagnostics: Vec<ProfileDiagnostic>,
    pub validated_by_core: bool,
    pub reloaded: bool,
}
