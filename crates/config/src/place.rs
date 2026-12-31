use serde::{Deserialize, Serialize};

/// Where new clips go.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Place {
    Pc,
    GoogleDrive,
    #[serde(rename = "onedrive")]
    OneDrive,
}

impl Place {
    /// `None` for this PC.
    pub fn cloud(self) -> Option<Cloud> {
        match self {
            Self::Pc => None,
            Self::GoogleDrive => Some(Cloud::GoogleDrive),
            Self::OneDrive => Some(Cloud::OneDrive),
        }
    }
}

/// A place on the internet for clips.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Cloud {
    GoogleDrive,
    OneDrive,
}

impl Cloud {
    pub const ALL: [Self; 2] = [Self::GoogleDrive, Self::OneDrive];

    /// The name in files.
    pub fn id(self) -> &'static str {
        match self {
            Self::GoogleDrive => "google-drive",
            Self::OneDrive => "onedrive",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cloud| cloud.id() == id)
    }

    /// The name for people.
    pub fn name(self) -> &'static str {
        match self {
            Self::GoogleDrive => "Google Drive",
            Self::OneDrive => "OneDrive",
        }
    }

    pub fn place(self) -> Place {
        match self {
            Self::GoogleDrive => Place::GoogleDrive,
            Self::OneDrive => Place::OneDrive,
        }
    }
}
