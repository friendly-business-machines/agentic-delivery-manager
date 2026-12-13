use agentic_delivery_manager::{
    issues::*,
    runner::{issue_execution::IssueCallOutcome, ports::PortFuture},
};
pub const TITLE: &str = "Conformance created issue";
pub const BODY: &str = "Native **Markdown**\n\nKeep paragraphs.";
pub const UPDATED_TITLE: &str = "Conformance edited issue";
pub const UPDATED_BODY: &str = "Updated **Markdown**\n\nExact native field.";
#[derive(Clone, Copy)]
pub enum Step {
    Capabilities,
    Metadata,
    EmptyList,
    List,
    Search,
    Get,
    Create,
    Update,
    Transition,
}
pub trait BasicFixture {
    fn provider(&self) -> Provider;
    fn reference(&self, created: bool) -> IssueRef;
    fn status(&self, transitioned: bool) -> NativeStatus;
    fn arm(&self, step: Step);
    fn execute(&self, action: IssueAction) -> PortFuture<'_, IssueCallOutcome>;
}
async fn call(fixture: &dyn BasicFixture, step: Step, action: IssueAction) -> IssueResult {
    let operation = action.operation();
    fixture.arm(step);
    let outcome = fixture
        .execute(action)
        .await
        .expect("fixture execution boundary");
    let (result, started) = match outcome {
        IssueCallOutcome::Confirmed {
            result,
            external_started,
        } => (*result, external_started),
        IssueCallOutcome::Sanitized {
            result,
            external_started,
        } => (result.into_result(), external_started),
        IssueCallOutcome::Uncertain { .. } => {
            panic!("basic fixture did not produce attributable evidence")
        }
    };
    result.validate().expect("schema-valid provider result");
    assert_eq!(result.operation, operation);
    assert_ne!(
        result.outcome,
        Outcome::Unsupported,
        "a provider-wide placeholder is not basic conformance"
    );
    assert!(result.error.is_none(), "basic fixture failed");
    if operation.is_mutation() {
        assert!(
            started,
            "native mutation must have attributable start evidence"
        )
    }
    result
}
fn issue(result: IssueResult) -> Box<IssueRecord> {
    assert_eq!(result.outcome, Outcome::Succeeded);
    let ResultData::Issue(issue) = result.data else {
        panic!("native issue result required")
    };
    issue
}
/// The same native lifecycle contract is reused as each concrete provider lands.
/// A passing single-provider invocation is not evidence that the other five pass.
pub async fn basic_conformance(f: &dyn BasicFixture) {
    let caps = call(f, Step::Capabilities, IssueAction::Capabilities).await;
    let ResultData::Capabilities(caps) = caps.data else {
        panic!()
    };
    for op in [
        Operation::List,
        Operation::Get,
        Operation::Create,
        Operation::Update,
        Operation::Transition,
    ] {
        assert!(caps.operations[&op].implemented);
        assert!(!matches!(
            caps.operations[&op].availability,
            Availability::Unavailable { .. }
        ));
    }
    let metadata = call(
        f,
        Step::Metadata,
        IssueAction::Metadata {
            categories: vec![MetadataKind::Statuses, MetadataKind::Labels],
            page: PageRequest::default(),
        },
    )
    .await;
    let ResultData::Metadata(metadata) = metadata.data else {
        panic!()
    };
    let statuses = &metadata.categories[&MetadataKind::Statuses].items;
    let initial = f.status(false);
    assert!(
        statuses
            .iter()
            .any(|s| initial.id.as_ref().is_some_and(|id| id == &s.id)
                || initial.name.as_ref().is_some_and(|name| name == &s.name))
    );
    let empty = call(
        f,
        Step::EmptyList,
        IssueAction::List {
            query: IssueQuery::default(),
        },
    )
    .await;
    assert_eq!(empty.outcome, Outcome::Empty);
    let ResultData::Issues(empty) = empty.data else {
        panic!()
    };
    assert!(empty.items.is_empty());
    assert_eq!(empty.completeness, Completeness::Complete);
    for (step, text) in [
        (Step::List, None),
        (Step::Search, Some("Initial native issue".into())),
    ] {
        let result = call(
            f,
            step,
            IssueAction::List {
                query: IssueQuery {
                    text,
                    ..Default::default()
                },
            },
        )
        .await;
        let ResultData::Issues(page) = result.data else {
            panic!()
        };
        assert_eq!(page.items.len(), 1);
        assert_eq!(page.items[0].reference, f.reference(false));
        assert_eq!(page.items[0].reference.provider, f.provider());
    }
    let existing = issue(
        call(
            f,
            Step::Get,
            IssueAction::Get {
                issue: f.reference(false),
            },
        )
        .await,
    );
    assert_eq!(existing.reference, f.reference(false));
    assert_eq!(existing.status, initial);
    let created = issue(
        call(
            f,
            Step::Create,
            IssueAction::Create {
                fields: CreateFields {
                    title: TITLE.into(),
                    description: Some(BODY.into()),
                    status: Some(initial.clone()),
                    labels: vec![],
                    assignees: vec![],
                    provider_fields: Default::default(),
                },
            },
        )
        .await,
    );
    assert_eq!(created.reference, f.reference(true));
    assert_eq!(created.title, TITLE);
    assert_eq!(created.description.as_deref(), Some(BODY));
    assert_eq!(created.status, initial);
    let updated = issue(
        call(
            f,
            Step::Update,
            IssueAction::Update {
                issue: f.reference(true),
                patch: IssuePatch {
                    title: Some(UPDATED_TITLE.into()),
                    description: FieldPatch::Set(UPDATED_BODY.into()),
                    ..Default::default()
                },
            },
        )
        .await,
    );
    assert_eq!(updated.reference, created.reference);
    assert_eq!(updated.title, UPDATED_TITLE);
    assert_eq!(updated.description.as_deref(), Some(UPDATED_BODY));
    assert_eq!(updated.labels, created.labels);
    assert_eq!(updated.assignees, created.assignees);
    assert_eq!(updated.status, created.status);
    let transitioned = issue(
        call(
            f,
            Step::Transition,
            IssueAction::Transition {
                issue: f.reference(true),
                status: f.status(true),
            },
        )
        .await,
    );
    assert_eq!(transitioned.reference, created.reference);
    assert_eq!(transitioned.status, f.status(true));
    assert_eq!(transitioned.title, UPDATED_TITLE);
    assert_eq!(transitioned.description, updated.description);
}
