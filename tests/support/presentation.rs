//! Shared SmartView and shelf fixtures.
use super::*;
pub(super) fn sample_smart_views() -> Vec<SuyoriSmartView> {
    vec![SuyoriSmartView {
        metadata: ObjectMeta {
            name: Some("prod-home-views".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriSmartViewSpec {
            instance_ref: "prod".to_owned(),
            views: vec![
                SmartViewDefinition {
                    id: "continue_watching".to_owned(),
                    title: "Continue Watching".to_owned(),
                    domain: SmartViewDomain::Mixed,
                    uses: vec![SmartViewUse::Home],
                    builtin: Some(SmartViewBuiltin::ContinueWatching),
                    base_catalog_ref: None,
                    base_view_ref: None,
                    filter: None,
                    scoring: Vec::new(),
                    sort: vec![SmartViewSortRule {
                        by: SmartViewSortField::LibraryLastWatchedAt,
                        direction: SortDirection::Desc,
                    }],
                    deduplicate_by: None,
                    limit: Some(25),
                },
                SmartViewDefinition {
                    id: "missed_sequels_anime".to_owned(),
                    title: "Sequels You Missed".to_owned(),
                    domain: SmartViewDomain::Anime,
                    uses: vec![
                        SmartViewUse::Home,
                        SmartViewUse::Discovery,
                        SmartViewUse::Notification,
                    ],
                    builtin: Some(SmartViewBuiltin::MissedSequels),
                    base_catalog_ref: None,
                    base_view_ref: None,
                    filter: Some(Predicate::All {
                        all: vec![
                            Predicate::Field {
                                field: PredicateField::MediaDomain,
                                op: PredicateOp::Eq,
                                value: Some(json!("anime")),
                            },
                            Predicate::Not {
                                not: Box::new(Predicate::Field {
                                    field: PredicateField::LibraryInLibrary,
                                    op: PredicateOp::Eq,
                                    value: Some(json!(true)),
                                }),
                            },
                            Predicate::RelationExists {
                                relation_exists: RelationExistsPredicate {
                                    relation_type: RelationType::Prequel,
                                    max_depth: Some(1),
                                    where_clause: Box::new(Predicate::Field {
                                        field: PredicateField::LibraryStatus,
                                        op: PredicateOp::Eq,
                                        value: Some(json!("completed")),
                                    }),
                                },
                            },
                        ],
                    }),
                    scoring: vec![SmartViewScoringRule {
                        when: Predicate::Field {
                            field: PredicateField::MediaCommunityScore,
                            op: PredicateOp::Gte,
                            value: Some(json!(75)),
                        },
                        weight: 15.0,
                    }],
                    sort: vec![SmartViewSortRule {
                        by: SmartViewSortField::ComputedScore,
                        direction: SortDirection::Desc,
                    }],
                    deduplicate_by: Some(DeduplicateBy::CanonicalId),
                    limit: Some(30),
                },
            ],
        },
    }]
}

pub(super) fn sample_shelf_layouts() -> Vec<SuyoriShelfLayout> {
    vec![SuyoriShelfLayout {
        metadata: ObjectMeta {
            name: Some("prod-home-shelves".to_owned()),
            namespace: Some("suyori".to_owned()),
            ..ObjectMeta::default()
        },
        spec: SuyoriShelfLayoutSpec {
            instance_ref: "prod".to_owned(),
            policy: ShelfPolicySpec {
                allow_profile_overrides: true,
                locked_shelf_ids: vec!["home_continue_watching".to_owned()],
            },
            layouts: vec![
                ShelfPlacementLayoutSpec {
                    placement: ShelfPlacement::Home,
                    shelves: vec![
                        ShelfDefinitionSpec {
                            id: "home_continue_watching".to_owned(),
                            title: "Continue Watching".to_owned(),
                            source: ShelfSourceSpec::SmartViewRef {
                                smart_view_ref: "continue_watching".to_owned(),
                            },
                            max_items: Some(20),
                            exclude_items_from_shelves: Vec::new(),
                            visible_to_roles: Vec::new(),
                            empty_behavior: Some(EmptyBehavior::Hide),
                            degraded_behavior: Some(DegradedBehavior::ServeStale),
                        },
                        ShelfDefinitionSpec {
                            id: "home_missed_sequels".to_owned(),
                            title: "Sequels You Missed".to_owned(),
                            source: ShelfSourceSpec::SmartViewRef {
                                smart_view_ref: "missed_sequels_anime".to_owned(),
                            },
                            max_items: Some(20),
                            exclude_items_from_shelves: vec!["home_continue_watching".to_owned()],
                            visible_to_roles: vec!["operator".to_owned(), "member".to_owned()],
                            empty_behavior: Some(EmptyBehavior::Hide),
                            degraded_behavior: Some(DegradedBehavior::Hide),
                        },
                    ],
                },
                ShelfPlacementLayoutSpec {
                    placement: ShelfPlacement::Discover,
                    shelves: vec![ShelfDefinitionSpec {
                        id: "discover_trending".to_owned(),
                        title: "Trending".to_owned(),
                        source: ShelfSourceSpec::CatalogRef {
                            catalog_ref: "anime_trending".to_owned(),
                        },
                        max_items: Some(25),
                        exclude_items_from_shelves: Vec::new(),
                        visible_to_roles: Vec::new(),
                        empty_behavior: Some(EmptyBehavior::ShowEmpty),
                        degraded_behavior: Some(DegradedBehavior::ServeStale),
                    }],
                },
            ],
        },
    }]
}
