//! Fixed test-runner markers only. Never log paths, handles or profile data.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Directory {
    Stage,
    Destination,
    Source,
}

pub fn observation(blocked: Option<Directory>) {
    let status = match blocked {
        None => "accepted",
        Some(Directory::Stage) => "unsupported_stage",
        Some(Directory::Destination) => "unsupported_destination",
        Some(Directory::Source) => "unsupported_source",
    };
    println!("RLQ_DIRECTORY_FLUSH={status}");
}

pub fn recovery_observation(blocked: Option<Directory>) {
    let status = match blocked {
        None => "accepted",
        Some(Directory::Stage) => panic!("already promoted directory cannot flush a stage"),
        Some(Directory::Destination) => "unsupported_destination",
        Some(Directory::Source) => "unsupported_source",
    };
    println!("RLQ_RECOVERY_FLUSH={status}");
}

pub fn metadata_observation(unsupported: bool) {
    let status = if unsupported {
        "unsupported"
    } else {
        "accepted"
    };
    println!("RLQ_METADATA_FLUSH={status}");
}

pub enum Step {
    FileAcl,
    ParentAcl,
    Cleanup,
    Destination,
    Exercise,
    Metadata,
    Payload,
    Profile,
    Ready,
    Reconcile,
    Rename,
    Reopen,
    Root,
    Stage,
    Writer,
}

impl Step {
    pub fn note(self) {
        let phase = match self {
            Self::FileAcl => "file_acl",
            Self::ParentAcl => "parent_acl",
            Self::Cleanup => "cleanup",
            Self::Destination => "destination",
            Self::Exercise => "exercise",
            Self::Metadata => "metadata",
            Self::Payload => "payload",
            Self::Profile => "profile",
            Self::Ready => "ready",
            Self::Reconcile => "reconcile",
            Self::Rename => "rename",
            Self::Reopen => "reopen",
            Self::Root => "root",
            Self::Stage => "stage",
            Self::Writer => "writer",
        };
        println!("RLQ_STEP={phase}");
    }
}
