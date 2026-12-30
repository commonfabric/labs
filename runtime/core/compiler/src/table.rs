//! PLAN-5 authoring surface, template attributes and operation dispatch.
use commonfabric_core_oplib::profile::BootstrapLibraryOp as Op;
use serde::Serialize;
use std::collections::BTreeMap;

type Names<T> = BTreeMap<&'static str, T>;
#[derive(Serialize)]
pub struct Export {
    pub kind: &'static str,
    pub type_only: bool,
    pub arities: &'static [usize],
}
#[derive(Serialize)]
pub struct Member {
    pub signature: &'static str,
    pub writes: bool,
}
#[derive(Serialize)]
pub struct Component {
    pub element: &'static str,
    pub attributes: Names<&'static str>,
}
#[derive(Serialize)]
pub struct Operation {
    pub signature: &'static str,
    pub writes: bool,
    pub library: Option<u32>,
}
#[derive(Serialize)]
pub struct Table {
    pub exports: Names<Export>,
    pub members: Names<Names<Member>>,
    pub writes: Vec<String>,
    pub components: Names<Component>,
    pub native: Vec<&'static str>,
    pub standard: Names<Names<Operation>>,
}
impl Table {
    pub fn writes(&self, owner: &str, method: &str) -> bool {
        self.members
            .get(owner)
            .and_then(|m| m.get(method))
            .is_some_and(|m| m.writes)
            || self
                .standard
                .get(owner)
                .and_then(|m| m.get(method))
                .is_some_and(|m| m.writes)
    }
}
const BUTTON_SIZE: &str =
    "?\"xs\" | \"sm\" | \"md\" | \"lg\" | \"xl\" | \"icon\" | \"default\" | \"sm\" | \"lg\"";
const DRAG_ENTER: &str = "?EventHandler<{ sourceCell: any; type?: string }>";
const DROP: &str = "?EventHandler< { sourceCell: any; sourceCellRef?: { id: string; space: string; path: string[] }; type?: string; } >";
const BRIDGE: &str = "?{ readonly resources: Readonly<Record<string, object>>; }";
const RESOURCE_KINDS: &str =
    "?Record< string, \"cell\" | \"readonly\" | \"stream\" | \"sqlite\" | \"presence\" >";
const CONTROL_SIZE: &str = "?\"xs\" | \"sm\" | \"md\" | \"lg\" | \"xl\" | CellLike<string>";
const INPUT_TYPE: &str = "?| \"text\" | \"password\" | \"email\" | \"number\" | \"tel\" | \"url\" | \"search\" | \"date\" | \"time\" | \"datetime-local\" | \"month\" | \"week\" | \"color\" | \"file\" | \"range\" | \"hidden\"";
const SELECT_CHANGE: &str =
    "?EventHandler< { items: { label: string; value: any }[]; value: any | any[] } >";
const TEXT_CHANGE: &str = "?EventHandler< { value: string; oldValue: string; name: string } >";
const TEXT_KEYDOWN: &str = "?EventHandler<{ key: string; value: string; shiftKey: boolean; ctrlKey: boolean; metaKey: boolean; altKey: boolean; name: string; }>";
const TIMING: &str = "?\"immediate\" | \"debounce\" | \"throttle\" | \"blur\"";
const NO_DATA_EVENT: &str = "?ControlEvent<Record<string, never>>";
const KEYBIND_EVENT: &str = concat!(
    "?ControlEvent<{ code: string; key: string; alt: boolean; ",
    "ctrl: boolean; meta: boolean; shift: boolean; repeat: boolean; }>"
);
const TEXT_VARIANT: &str = concat!(
    r#"?| "caption" | "body-compact" | "body" | "body-large" | "heading-sm" "#,
    r#"| "heading-md" | "heading-lg""#
);
const TEXT_TONE: &str = concat!(
    r#"?| "default" | "muted" | "tertiary" | "disabled" | "primary" | "success" "#,
    r#"| "warning" | "error""#
);
pub fn language() -> Table {
    let mut exports = Names::new();
    for (name, kind, arities) in [
        ("AddIntegrity", "type", &[2][..]),
        ("AdmitsSender", "type", &[1][..]),
        ("RequiresOwner", "type", &[1][..]),
        ("AllowListingSkip", "type", &[1][..]),
        ("UserRole", "type", &[1][..]),
        ("AnyOf", "type", &[1][..]),
        ("AuthoredByCurrentUser", "type", &[1][..]),
        ("AuthoredForCurrentUser", "type", &[1][..]),
        ("BlobRef", "type", &[0][..]),
        ("Available", "type", &[1][..]),
        ("CFC_ATOM_TYPE", "const", &[0][..]),
        ("CFC_CANONICAL_ALIAS_NAMES", "const", &[0][..]),
        ("CFC_CONCEPT_KIND", "const", &[0][..]),
        ("CFC_FUSE_ATOM_CLASS", "const", &[0][..]),
        ("CFC_RUNTIME_SUBJECT", "const", &[0][..]),
        ("Cfc", "type", &[2][..]),
        ("CfcAtom", "type", &[0][..]),
        ("CfcAtomObject", "interface", &[0][..]),
        ("CfcBoundaryContextAtom", "type", &[0][..]),
        ("CfcBuiltinAtom", "type", &[0][..]),
        ("CfcCanonicalAliasName", "type", &[0][..]),
        ("CfcCaveatAssessmentAtom", "type", &[0][..]),
        ("CfcCaveatAtom", "type", &[0][..]),
        ("CfcCaveatScreenedAtom", "type", &[0][..]),
        ("CfcConceptAtom", "type", &[0][..]),
        ("CfcDisclaimerAttachedAtom", "type", &[0][..]),
        ("CfcDisclosureAcknowledgedAtom", "type", &[0][..]),
        ("CfcDisclosureRenderedAtom", "type", &[0][..]),
        ("CfcExchangeRuleAuthoringInput", "type", &[0][..]),
        ("CfcExchangeRuleDeclaration", "type", &[1][..]),
        ("CfcExchangeRulesDeclaration", "type", &[1][..]),
        ("CfcExpiresAtom", "type", &[0][..]),
        ("CfcExternalFetchSource", "type", &[0][..]),
        ("CfcExternalIngestAtom", "type", &[0][..]),
        ("CfcFetchExternalIngestAtom", "type", &[0][..]),
        ("CfcHasRoleAtom", "type", &[0][..]),
        ("CfcHasRolePattern", "type", &[0][..]),
        ("CfcInjectionSafeAtom", "type", &[0][..]),
        ("CfcJsonArray", "interface", &[0][..]),
        ("CfcJsonValue", "type", &[0][..]),
        ("CfcModulePolicyRefAtom", "type", &[0][..]),
        ("CfcNamedPolicyRefAtom", "type", &[0][..]),
        ("CfcNetworkProvenanceAtom", "type", &[0][..]),
        ("CfcPatternString", "type", &[0][..]),
        ("CfcPatternVariable", "type", &[0][..]),
        ("CfcPersonalSpaceAtom", "type", &[0][..]),
        ("CfcPolicyRefAtom", "type", &[0][..]),
        ("CfcPolicySubjectCommitment", "type", &[0][..]),
        ("CfcPromptSlotBoundAtom", "type", &[2][..]),
        ("CfcPromptSlotInfluenceAtom", "type", &[1][..]),
        ("CfcPromptSlotRunManifest", "type", &[0][..]),
        ("CfcResourceAtom", "type", &[0][..]),
        ("CfcSpaceAtom", "type", &[0][..]),
        ("CfcStamp", "type", &[2][..]),
        ("CfcThisPolicyModuleIdentityPattern", "type", &[0][..]),
        ("CfcThisPolicyPattern", "type", &[0][..]),
        ("CfcThisPolicySubjectPattern", "type", &[0][..]),
        ("CfcUrlFetchExternalIngestAtom", "type", &[0][..]),
        ("CfcUserAtom", "type", &[0][..]),
        ("CfcUserPattern", "type", &[0][..]),
        ("CfcUserSurfaceInputAtom", "type", &[0][..]),
        ("CfcVouchedChannelExternalIngestAtom", "type", &[0][..]),
        ("Collection", "type", &[1][..]),
        ("CommandByAction", "type", &[5][..]),
        ("Confidential", "type", &[2][..]),
        ("CurrentPrincipal", "type", &[0][..]),
        ("Default", "type", &[2][..]),
        ("EmbeddingRequest", "interface", &[1][..]),
        ("EmbeddingResult", "interface", &[1][..]),
        ("ExactCopy", "type", &[2][..]),
        ("HandlerContext", "interface", &[0][..]),
        ("InstanceRef", "type", &[1][..]),
        ("Integrity", "type", &[2][..]),
        ("InterfaceRow", "type", &[1][..]),
        ("JSX", "namespace", &[0][..]),
        ("Kept", "type", &[1][..]),
        ("MaxConfidentiality", "type", &[2][..]),
        ("Members", "type", &[1][..]),
        ("NearestOptions", "interface", &[0][..]),
        ("NearestResult", "interface", &[1][..]),
        ("PathValue", "type", &[2][..]),
        ("Pattern", "type", &[2][..]),
        ("PatternContext", "interface", &[0][..]),
        ("PatternOptions", "interface", &[0][..]),
        ("PatternRef", "interface", &[2][..]),
        ("PatternState", "type", &[1][..]),
        ("PerRowRef", "type", &[2][..]),
        ("PerSession", "type", &[1][..]),
        ("PerSpace", "type", &[1][..]),
        ("PerUser", "type", &[1][..]),
        ("PolicyOf", "type", &[1][..]),
        ("Access", "type", &[0][..]),
        ("Principal", "type", &[0][..]),
        ("Projection", "type", &[1][..]),
        ("ProjectionOf", "type", &[2][..]),
        ("ProjectionPath", "type", &[3][..]),
        ("Reclassified", "type", &[2][..]),
        ("Ref", "type", &[2][..]),
        ("RefValue", "type", &[1][..]),
        ("RepresentsCurrentUser", "type", &[1][..]),
        ("RequiresIntegrity", "type", &[2][..]),
        ("RequiresMemberIntegrity", "type", &[4][..]),
        ("Mail", "interface", &[0][..]),
        ("MailAddress", "interface", &[0][..]),
        ("MailAttachment", "interface", &[0][..]),
        ("SearchSpan", "interface", &[0][..]),
        ("Statement", "interface", &[0][..]),
        ("THIS_POLICY", "const", &[0][..]),
        ("TextSearchOptions", "interface", &[1][..]),
        ("TextSearchResult", "interface", &[1][..]),
        ("TrustedActionUiContract", "type", &[4][..]),
        ("TrustedActionWrite", "type", &[4][..]),
        ("TrustedActionWriteWithIntegrity", "type", &[5][..]),
        ("UI", "const", &[0][..]),
        ("Unavailable", "type", &[1][..]),
        ("UnavailableReason", "type", &[0][..]),
        ("Vector", "interface", &[1][..]),
        ("Verb", "type", &[1][..]),
        ("Wish", "type", &[3][..]),
        ("Anchor", "type", &[0][..]),
        ("Text", "type", &[0][..]),
        ("TextRange", "type", &[0][..]),
        ("TextChange", "interface", &[0][..]),
        ("FieldAnchors", "type", &[0][..]),
        ("anchorsOf", "function", &[0][..]),
        ("Writable", "interface", &[1][..]),
        ("WriteAuthorizedBy", "type", &[2][..]),
        ("WritePolicyAnyOf", "type", &[2][..]),
        ("cfcAtom", "const", &[0][..]),
        ("cfcPattern", "const", &[0][..]),
        ("once", "function", &[1, 1][..]),
        ("agent", "function", &[1][..]),
        ("generateText", "function", &[0][..]),
        ("generateObject", "function", &[1][..]),
        ("fetchText", "function", &[0][..]),
        ("fetchJson", "function", &[1][..]),
        ("fetch", "function", &[1, 0][..]),
        ("llmDialog", "function", &[0][..]),
        ("embed", "function", &[1][..]),
        ("exchangeRule", "function", &[1][..]),
        ("exchangeRules", "function", &[1][..]),
        ("handler", "function", &[2][..]),
        ("decode", "function", &[1][..]),
        ("hasError", "function", &[0][..]),
        ("htmlToMarkdown", "function", &[0][..]),
        ("principalOf", "function", &[0][..]),
        ("onInsert", "function", &[0][..]),
        ("space", "function", &[0][..]),
        ("members", "function", &[0][..]),
        ("myRole", "function", &[0][..]),
        ("hasIntegrity", "function", &[1][..]),
        ("isObsolete", "function", &[0][..]),
        ("isPending", "function", &[0][..]),
        ("listWithSkip", "function", &[1][..]),
        ("requireIntegrity", "function", &[1][..]),
        ("isReady", "function", &[1][..]),
        ("isRefused", "function", &[0][..]),
        ("isSyncing", "function", &[0][..]),
        ("isUnavailable", "function", &[0][..]),
        ("nearest", "function", &[2][..]),
        ("parseMail", "function", &[0][..]),
        ("pattern", "function", &[3, 2][..]),
        ("searchText", "function", &[1][..]),
        ("sha256", "function", &[0][..]),
        ("toVector", "function", &[0][..]),
        ("unavailable", "function", &[1][..]),
        ("v", "function", &[0][..]),
    ] {
        exports.insert(
            name,
            Export {
                kind,
                arities,
                type_only: !matches!(kind, "const" | "function")
                    || matches!(
                        name,
                        "CFC_ATOM_TYPE"
                            | "CFC_CANONICAL_ALIAS_NAMES"
                            | "CFC_CONCEPT_KIND"
                            | "CFC_FUSE_ATOM_CLASS"
                            | "CFC_RUNTIME_SUBJECT"
                    ),
            },
        );
    }
    let mut members = Names::new();
    members.insert(
        "Text",
        Names::from([
            (
                "anchor",
                Member {
                    signature: "anchor(offset: number, version?: number): Anchor;",
                    writes: false,
                },
            ),
            (
                "range",
                Member {
                    signature: "range(from: number, to: number, version?: number): TextRange;",
                    writes: false,
                },
            ),
            (
                "applyChanges",
                Member {
                    signature: "applyChanges(changes: readonly TextChange[]): void;",
                    writes: true,
                },
            ),
        ]),
    );
    members.insert(
        "Collection",
        Names::from([
            (
                "insertAfter",
                Member {
                    signature: "insertAfter(row: Row | NewRow<Row>, anchor: Row): void;",
                    writes: true,
                },
            ),
            (
                "insertBefore",
                Member {
                    signature: "insertBefore(row: Row | NewRow<Row>, anchor: Row): void;",
                    writes: true,
                },
            ),
            (
                "moveAfter",
                Member {
                    signature: "moveAfter(row: Row, anchor: Row): void;",
                    writes: true,
                },
            ),
            (
                "moveBefore",
                Member {
                    signature: "moveBefore(row: Row, anchor: Row): void;",
                    writes: true,
                },
            ),
            (
                "push",
                Member {
                    signature: "push(...rows: (Row | NewRow<Row>)[]): number;",
                    writes: true,
                },
            ),
            (
                "remove",
                Member {
                    signature: "remove(row: Row): void;",
                    writes: true,
                },
            ),
        ]),
    );
    members.insert(
        "HandlerContext",
        Names::from([(
            "random",
            Member {
                signature: "readonly random: () => number;",
                writes: false,
            },
        )]),
    );
    members.insert(
        "PatternContext",
        Names::from([(
            "time",
            Member {
                signature: concat!(
                    "readonly time: ( period: ",
                    "| { readonly minutes: number; readonly hours?: never } ",
                    "| { readonly hours: number; readonly minutes?: never }, ) => number;"
                ),
                writes: false,
            },
        )]),
    );
    let bind = concat!(
        "bind<const Bound extends object>( inputs: Bound & BoundInputs<Input, Bound>, ",
        "): PatternRef<Omit<Input, keyof Bound>, Output>;"
    );
    members.insert(
        "PatternRef",
        Names::from([(
            "bind",
            Member {
                signature: bind,
                writes: false,
            },
        )]),
    );
    members.insert(
        "TextSearchOptions",
        Names::from([(
            "fields",
            Member {
                signature: "fields(row: Row): readonly string[];",
                writes: false,
            },
        )]),
    );
    members.insert(
        "Writable",
        Names::from([
            (
                "get",
                Member {
                    signature: "get(): T;",
                    writes: false,
                },
            ),
            (
                "set",
                Member {
                    signature: "readonly set: (value: T) => void;",
                    writes: true,
                },
            ),
        ]),
    );
    let mut components = Names::new();
    components.insert(
        "cf-button",
        Component {
            element: "CFButton",
            attributes: Names::from([
                ("$name", "?CellLike<unknown>"),
                (
                    "color",
                    "?\"neutral\" | \"primary\" | \"accent\" | \"danger\"",
                ),
                ("disabled", "?boolean"),
                ("outline", "?boolean"),
                ("size", BUTTON_SIZE),
                ("type", "?\"button\" | \"submit\" | \"reset\""),
                (
                    "variant",
                    "?\"solid\" | \"outline\" | \"ghost\" | CellLike<string>",
                ),
            ]),
        },
    );
    components.insert(
        "cf-checkbox",
        Component {
            element: "CFCheckbox",
            attributes: Names::from([
                ("$checked", "?CellLike<boolean>"),
                ("checked", "?boolean"),
                ("disabled", "?boolean"),
                ("indeterminate", "?boolean"),
                ("oncf-change", "?EventHandler<any>"),
            ]),
        },
    );
    components.insert(
        "cf-drag-source",
        Component {
            element: "CFDragSource",
            attributes: Names::from([
                ("$cell", "CellLike<any>"),
                ("disabled", "?boolean"),
                ("oncf-drag-end", "?EventHandler<{ cell: any }>"),
                ("oncf-drag-start", "?EventHandler<{ cell: any }>"),
                ("type", "?string"),
            ]),
        },
    );
    components.insert(
        "cf-drop-zone",
        Component {
            element: "CFDropZone",
            attributes: Names::from([
                ("accept", "?string"),
                ("oncf-drag-enter", DRAG_ENTER),
                ("oncf-drag-leave", "?EventHandler<{}>"),
                ("oncf-drop", DROP),
            ]),
        },
    );
    components.insert(
        "cf-hstack",
        Component {
            element: "CFHStack",
            attributes: Names::from([
                (
                    "align",
                    "?\"start\" | \"center\" | \"end\" | \"stretch\" | \"baseline\"",
                ),
                ("gap", "?TailwindNumberType"),
                (
                    "justify",
                    "?\"start\" | \"center\" | \"end\" | \"between\" | \"around\" | \"evenly\"",
                ),
                ("padding", "?TailwindNumberType"),
                ("pb", "?TailwindNumberType"),
                ("pl", "?TailwindNumberType"),
                ("pr", "?TailwindNumberType"),
                ("pt", "?TailwindNumberType"),
                ("px", "?TailwindNumberType"),
                ("py", "?TailwindNumberType"),
                ("reverse", "?boolean"),
                ("wrap", "?boolean"),
            ]),
        },
    );
    components.insert(
        "cf-iframe",
        Component {
            element: "CFIframe",
            attributes: Names::from([
                ("$context", "?CellLike<any>"),
                ("assets", "?Readonly<Record<string, string>>"),
                ("bridge", BRIDGE),
                ("context", "?object"),
                ("resourceKinds", RESOURCE_KINDS),
                ("script", "?string"),
                ("src", "string"),
            ]),
        },
    );
    components.insert(
        "cf-space-act",
        Component {
            element: "CFSpaceAct",
            attributes: Names::from([
                (
                    "act",
                    r#""create" | "grant" | "revoke" | "leave" | "delete""#,
                ),
                ("verb", "string"),
                ("space", "?string"),
                ("subject", "?Principal"),
                ("role", "?string"),
                ("root", "?string"),
                (
                    "bindings",
                    "?readonly { id: number; value: string | number | boolean }[]",
                ),
                (
                    "subjects",
                    "?readonly { role: string; subject: Principal }[]",
                ),
            ]),
        },
    );
    components.insert(
        "cf-access",
        Component {
            element: "CFAccess",
            attributes: Names::from([("value", "Access")]),
        },
    );
    components.insert(
        "cf-principal",
        Component {
            element: "CFPrincipal",
            attributes: Names::from([("value", "Principal")]),
        },
    );
    components.insert(
        "cf-principal-input",
        Component {
            element: "CFPrincipalInput",
            attributes: Names::from([("oncf-change", "?(event: { value: Principal }) => void")]),
        },
    );
    // A finder for one person. A pick hands the pattern one reference and
    // nothing else: an address, or a principal by the principal event.
    components.insert(
        "cf-person-input",
        Component {
            element: "CFPersonInput",
            attributes: Names::from([
                ("allowAddress", "?boolean"),
                ("excludeAddresses", "?PersonAddresses"),
                ("excludePrincipals", "?PersonPrincipals"),
                ("includeSelf", "?boolean"),
                ("oncf-pick-address", "?(event: { address: string }) => void"),
                (
                    "oncf-pick-principal",
                    "?(event: { value: Principal }) => void",
                ),
                ("placeholder", "?string"),
            ]),
        },
    );
    // A group of people, as a row of faces. Its people are references, in
    // one list of each kind; the viewer's host says who they are.
    components.insert(
        "cf-people",
        Component {
            element: "CFPeople",
            attributes: Names::from([
                ("addresses", "?PersonAddresses"),
                ("max", "?number"),
                ("principals", "?PersonPrincipals"),
            ]),
        },
    );
    components.insert(
        "cf-url-param",
        Component {
            element: "CFUrlParam",
            attributes: Names::from([
                ("name", "string"),
                ("value", "string"),
                (
                    "oncf-change",
                    "(event: { detail: { value: string } }) => void",
                ),
            ]),
        },
    );
    components.insert(
        "cf-input",
        Component {
            element: "CFInput",
            attributes: Names::from([
                ("$value", "?CellLike<string | number | null | undefined>"),
                ("accept", "?string"),
                ("autocomplete", "?string"),
                ("autofocus", "?boolean"),
                ("customStyle", "?string"),
                ("disabled", "?boolean"),
                ("error", "?boolean"),
                ("inputmode", "?string"),
                ("length", "?number"),
                ("list", "?string"),
                ("max", "?string"),
                ("maxlength", "?string"),
                ("min", "?string"),
                ("minlength", "?string"),
                ("multiple", "?boolean"),
                ("name", "?string"),
                ("oncf-blur", "?any"),
                ("oncf-change", "?any"),
                ("oncf-focus", "?any"),
                ("oncf-input", "?any"),
                ("oncf-invalid", "?any"),
                ("oncf-keydown", "?any"),
                ("oncf-submit", "?any"),
                ("pattern", "?string"),
                ("placeholder", "?string"),
                ("readonly", "?boolean"),
                ("required", "?boolean"),
                ("showValidation", "?boolean"),
                ("size", CONTROL_SIZE),
                ("spellcheck", "?boolean"),
                ("step", "?string"),
                ("timingDelay", "?number | string"),
                ("timingStrategy", "?string"),
                ("type", INPUT_TYPE),
                ("validationPattern", "?string"),
                ("value", "?string"),
            ]),
        },
    );
    components.insert(
        "cf-markdown",
        Component {
            element: "CFMarkdown",
            attributes: Names::from([
                ("$content", "?CellLike<string>"),
                ("compact", "?boolean"),
                ("content", "?string"),
                (
                    "oncf-checkbox-change",
                    "?EventHandler<{ index: number; checked: boolean }>",
                ),
                ("streaming", "?boolean"),
                ("variant", "?\"default\" | \"inverse\""),
            ]),
        },
    );
    components.insert(
        "cf-select",
        Component {
            element: "CFSelect",
            attributes: Names::from([
                ("$value", "CellLike<any | any[]>"),
                ("disabled", "?boolean"),
                ("items", "{ label: string; value: any }[]"),
                ("multiple", "?boolean"),
                ("name", "?string"),
                ("oncf-blur", "?EventHandler<any>"),
                ("oncf-change", SELECT_CHANGE),
                ("oncf-focus", "?EventHandler<any>"),
                ("placeholder", "?string"),
                ("required", "?boolean"),
                ("size", CONTROL_SIZE),
                ("visibleRows", "?number"),
            ]),
        },
    );
    const ORIENTATION: &str =
        "?| \"horizontal\" | \"vertical\" | CellLike<\"horizontal\" | \"vertical\">";
    components.insert(
        "cf-tabs",
        Component {
            element: "CFTabs",
            attributes: Names::from([
                ("$value", "?CellLike<string>"),
                ("value", "?string"),
                ("orientation", ORIENTATION),
                (
                    "oncf-change",
                    "?EventHandler<{ value: string; oldValue: string }>",
                ),
            ]),
        },
    );
    components.insert(
        "cf-tab-list",
        Component {
            element: "CFTabList",
            attributes: Names::from([
                ("orientation", ORIENTATION),
                (
                    "variant",
                    "?| \"underline\" | \"chip\" | CellLike<\"underline\" | \"chip\">",
                ),
            ]),
        },
    );
    components.insert(
        "cf-tab",
        Component {
            element: "CFTab",
            attributes: Names::from([
                ("value", "?string"),
                ("disabled", "?boolean | CellLike<boolean>"),
                ("selected", "?boolean | CellLike<boolean>"),
            ]),
        },
    );
    components.insert(
        "cf-tab-panel",
        Component {
            element: "CFTabPanel",
            attributes: Names::from([("value", "?string")]),
        },
    );
    components.insert(
        "cf-textarea",
        Component {
            element: "CFTextarea",
            attributes: Names::from([
                ("$value", "?CellLike<string | undefined>"),
                ("autoResize", "?boolean"),
                ("autocomplete", "?string"),
                ("autofocus", "?boolean"),
                ("cols", "?number"),
                ("disabled", "?boolean"),
                ("error", "?boolean"),
                ("maxlength", "?string"),
                ("minlength", "?string"),
                ("name", "?string"),
                (
                    "oncf-blur",
                    "?EventHandler<{ value: string; name: string }>",
                ),
                ("oncf-change", TEXT_CHANGE),
                (
                    "oncf-focus",
                    "?EventHandler<{ value: string; name: string }>",
                ),
                ("oncf-input", TEXT_CHANGE),
                ("oncf-keydown", TEXT_KEYDOWN),
                (
                    "oncf-submit",
                    "?EventHandler<{ value: string; name: string }>",
                ),
                ("placeholder", "?string"),
                ("readonly", "?boolean"),
                ("required", "?boolean"),
                ("resize", "?string"),
                ("rows", "?number"),
                ("size", CONTROL_SIZE),
                ("spellcheck", "?boolean"),
                ("timingDelay", "?number"),
                ("timingStrategy", TIMING),
                ("value", "?CellLike<string> | string"),
                ("wrap", "?string"),
            ]),
        },
    );
    components.insert(
        "cf-vstack",
        Component {
            element: "CFVStack",
            attributes: Names::from([
                (
                    "align",
                    "?\"start\" | \"center\" | \"end\" | \"stretch\" | \"baseline\"",
                ),
                ("gap", "?TailwindNumberType"),
                (
                    "justify",
                    "?\"start\" | \"center\" | \"end\" | \"between\" | \"around\" | \"evenly\"",
                ),
                ("padding", "?TailwindNumberType"),
                ("pb", "?TailwindNumberType"),
                ("pl", "?TailwindNumberType"),
                ("pr", "?TailwindNumberType"),
                ("pt", "?TailwindNumberType"),
                ("px", "?TailwindNumberType"),
                ("py", "?TailwindNumberType"),
                ("reverse", "?boolean"),
                ("wrap", "?boolean"),
            ]),
        },
    );
    for (name, element, attributes) in [
        ("cf-theme", "CFTheme", vec![("theme", "?theme")]),
        ("cf-screen", "CFScreen", vec![("scrollable", "?boolean")]),
        (
            "cf-vscroll",
            "CFVScroll",
            vec![
                ("flex", "?boolean"),
                ("showScrollbar", "?boolean"),
                ("fadeEdges", "?boolean"),
                ("snapToBottom", "?boolean"),
                (
                    "oncf-scroll",
                    "?EventHandler<{ scrollTop?: number; scrollHeight?: number; clientHeight?: number; scrollLeft?: number; scrollWidth?: number; clientWidth?: number; }>",
                ),
            ],
        ),
        (
            "cf-text",
            "CFText",
            vec![
                ("variant", TEXT_VARIANT),
                ("tone", TEXT_TONE),
                ("block", "?boolean"),
                ("truncate", "?boolean"),
            ],
        ),
        (
            "cf-heading",
            "CFHeading",
            vec![("level", "?number"), ("noMargin", "?boolean")],
        ),
        (
            "cf-separator",
            "CFSeparator",
            vec![
                ("orientation", r#"?"horizontal" | "vertical""#),
                ("decorative", "?boolean"),
            ],
        ),
        (
            "cf-chip",
            "CFChip",
            vec![
                ("label", "?string"),
                ("color", r#"?"neutral" | "primary" | "accent" | "danger""#),
                ("size", r#"?"xs" | "sm" | "md" | "lg" | "xl""#),
                ("removable", "?boolean"),
                ("interactive", "?boolean"),
                ("oncf-remove", NO_DATA_EVENT),
                ("oncf-click", NO_DATA_EVENT),
            ],
        ),
        (
            "cf-list-item",
            "CFListItem",
            vec![
                ("label", "?string"),
                ("description", "?string"),
                ("expandable", "?boolean"),
                ("expanded", "?boolean"),
                ("disabled", "?boolean"),
                ("oncf-click", NO_DATA_EVENT),
                ("oncf-expand", "?ControlEvent<{ expanded: boolean }>"),
            ],
        ),
        (
            "cf-map",
            "CFMap",
            vec![
                ("selection", "?number"),
                ("markers", "?readonly MapMarker[]"),
                ("center", "?MapPosition"),
                ("zoom", "?number"),
                ("fitToBounds", "?boolean"),
                ("interactive", "?boolean"),
                ("oncf-marker-click", "?ControlEvent<{ index: number }>"),
                ("oncf-click", "?ControlEvent<MapPosition>"),
                ("oncf-bounds-change", "?ControlEvent<MapView>"),
            ],
        ),
        (
            "cf-keybind",
            "CFKeybind",
            vec![
                ("name", "?string"),
                ("code", "?string"),
                ("ctrl", "?boolean"),
                ("meta", "?boolean"),
                ("alt", "?boolean"),
                ("shift", "?boolean"),
                ("ignoreEditable", "?boolean"),
                ("preventDefault", "?boolean"),
                ("stopPropagation", "?boolean"),
                ("allowRepeat", "?boolean"),
                ("oncf-keybind", KEYBIND_EVENT),
            ],
        ),
        (
            "cf-collapsible",
            "CFCollapsible",
            vec![
                ("open", "?boolean"),
                ("disabled", "?boolean"),
                ("oncf-toggle", "?ControlEvent<{ open: boolean }>"),
            ],
        ),
        (
            "cf-resizable-panel-group",
            "CFResizablePanelGroup",
            vec![
                ("direction", r#"?"horizontal" | "vertical""#),
                ("stackBelow", "?number"),
            ],
        ),
        (
            "cf-resizable-panel",
            "CFResizablePanel",
            vec![
                ("minSize", "?number"),
                ("defaultSize", "?number"),
                ("maxSize", "?number"),
                ("collapsible", "?boolean"),
                ("hideWhenStacked", "?boolean"),
            ],
        ),
        (
            "cf-resizable-handle",
            "CFResizableHandle",
            vec![("withHandle", "?boolean")],
        ),
        (
            "cf-card",
            "CFCard",
            vec![
                ("clickable", "?boolean"),
                ("data-authorship-card", "?string"),
            ],
        ),
        (
            "cf-badge",
            "CFBadge",
            vec![
                ("color", "?string"),
                ("variant", "?string"),
                ("size", "?string"),
                ("removable", "?boolean"),
            ],
        ),
        (
            "cf-avatar",
            "CFAvatar",
            vec![("name", "?string"), ("alt", "?string"), ("size", "?string")],
        ),
        (
            "cf-profile-badge",
            "CFProfileBadge",
            vec![
                ("$profile", "?CellLike<any>"),
                ("profile", "?CellLike<any>"),
                ("person", "?PersonReference"),
                (
                    "size",
                    r#"?"xs" | "sm" | "md" | "lg" | "xl" | CellLike<string>"#,
                ),
                (
                    "variant",
                    r#"?"full" | "chip" | "circle" | "hero" | CellLike<string>"#,
                ),
                ("fallbackName", "?string | CellLike<string>"),
                ("noNavigate", "?boolean"),
                ("showName", "?boolean"),
            ],
        ),
        (
            "cf-copy-button",
            "CFCopyButton",
            vec![
                ("text", "string | Record<string, string>"),
                (
                    "variant",
                    r#"?| "primary" | "secondary" | "destructive" | "outline" | "ghost" | "link" | "pill""#,
                ),
                (
                    "size",
                    r#"?| "xs" | "s" | "m" | "l" | "xl" | "icon" | "default" | "sm" | "md" | "lg""#,
                ),
                ("disabled", "?boolean"),
                ("feedbackDuration", "?number"),
                ("iconOnly", "?boolean"),
                (
                    "oncf-copy-success",
                    "?EventHandler<{ text: string; length: number }>",
                ),
                (
                    "oncf-copy-error",
                    "?EventHandler<{ error: Error; text: string }>",
                ),
            ],
        ),
        (
            "cf-code-editor",
            "CFCodeEditor",
            vec![
                ("value", "?string"),
                ("language", "?string"),
                ("disabled", "?boolean"),
                ("readonly", "?boolean"),
                ("placeholder", "?string"),
                ("wordWrap", "?boolean"),
                ("lineNumbers", "?boolean"),
                ("oncf-input", "?any"),
                ("oncf-change", "?any"),
                (
                    "oncf-selection-change",
                    "?EventHandler<{ from: number; to: number; version: number; hasUnconfirmedBefore: boolean }>",
                ),
            ],
        ),
        (
            "cf-cell-link",
            "CFCellLink",
            vec![
                ("link", "?string"),
                ("label", "?string"),
                ("$cell", "?CellLike<any>"),
                ("spaceName", "?string"),
                ("static", "?boolean"),
            ],
        ),
        (
            "cf-render",
            "CFRender",
            vec![
                ("$cell", "CellLike<any>"),
                ("variant", r#"?"full" | "chip" | "tile""#),
            ],
        ),
        (
            "cf-tags",
            "CFTags",
            vec![
                ("tags", "?string[]"),
                ("readonly", "?boolean"),
                ("oncf-change", "?EventHandler<{ tags: string[] }>"),
            ],
        ),
        (
            "cf-fab",
            "CFFab",
            vec![
                ("expanded", "?boolean"),
                ("variant", r#"?"default" | "primary""#),
                (
                    "position",
                    r#"?| "bottom-right" | "bottom-left" | "top-right" | "top-left" | "bottom-center""#,
                ),
                ("pending", "?boolean"),
                ("pinCount", "?number"),
                ("$messages", "?CellLike<any[]>"),
                ("$previewMessage", "?CellLike<string | null>"),
                ("placeholder", "?string"),
                ("oncf-fab-backdrop-click", "?EventHandler<{}>"),
                ("oncf-fab-escape", "?EventHandler<{}>"),
            ],
        ),
        (
            "cf-pattern-install",
            "CFPatternInstall",
            vec![
                ("patternId", "?string | CellLike<string>"),
                ("patternTitle", "?string | CellLike<string>"),
                ("author", "?string | CellLike<string>"),
                ("destinationName", "?string | CellLike<string>"),
                ("disabled", "?boolean | CellLike<boolean>"),
            ],
        ),
        (
            "cf-cfc-label",
            "CFCFCLabel",
            vec![
                ("$value", "CfcBinding"),
                ("data-cfc-label-surface", "?string"),
                ("atom", "?string"),
                ("kind", "?string"),
                ("variant", r#"?"full" | "badge""#),
                ("text", "?string"),
            ],
        ),
        (
            "cf-cfc-render-boundary",
            "CFCFCRenderBoundary",
            vec![
                ("$value", "?CfcBinding"),
                ("maxConfidentiality", "PublicCeiling"),
            ],
        ),
        (
            "cf-cfc-authorship",
            "CFCFCAuthorship",
            vec![
                ("$value", "CfcBinding"),
                ("author", "?CfcBinding"),
                ("$author", "?CfcBinding"),
                ("authorName", "?string"),
                ("badgePlacement", r#"?"start" | "end""#),
                ("data-badge-placement", r#"?"start" | "end""#),
                ("data-authorship-surface", "?string"),
                ("verifyTextIntegrity", "?boolean"),
                ("allowLiteralText", "?boolean"),
                ("requiredTextIntegrity", "?AuthorshipClaim"),
            ],
        ),
        (
            "cf-custody-answer",
            "CFCustodyAnswer",
            vec![
                ("$terms", "CfcBinding"),
                ("$policy", "CfcBinding"),
                ("$output", "CfcBinding"),
            ],
        ),
        (
            "cf-empty-state",
            "CFEmptyState",
            vec![("message", "?string | CellLike<string>")],
        ),
        (
            "cf-message-input",
            "CFMessageInput",
            vec![
                ("name", "?string"),
                ("placeholder", "?string"),
                ("buttonText", "?string"),
                ("disabled", "?boolean | CellLike<boolean>"),
                ("value", "?string | CellLike<string>"),
                ("size", CONTROL_SIZE),
                ("appearance", r#"?"rounded""#),
                ("oncf-send", "?EventHandler<{ message: string }>"),
            ],
        ),
        (
            "cf-file",
            "CFFile",
            vec![
                ("name", "?string"),
                ("oncf-files", "?event"),
                ("src", "?BlobRef"),
            ],
        ),
        (
            "cf-image-input",
            "CFImageInput",
            vec![
                ("multiple", "?boolean"),
                ("maxImages", "?number"),
                ("maxSizeBytes", "?number"),
                ("buttonText", "?string"),
                (
                    "variant",
                    r#"?"default" | "primary" | "secondary" | "outline" | "ghost" | "link" | "destructive""#,
                ),
                ("size", r#"?"default" | "sm" | "lg" | "icon""#),
                ("showPreview", "?boolean"),
                ("previewSize", r#"?"sm" | "md" | "lg""#),
                ("removable", "?boolean"),
                ("disabled", "?boolean"),
                ("includeData", "?boolean"),
                ("oncf-click", "?EventHandler<any>"),
                ("oncf-change", "?EventHandler<any>"),
            ],
        ),
        (
            "cf-submit-input",
            "CFSubmitInput",
            vec![
                ("value", "?string"),
                ("initialValue", "?string"),
                ("placeholder", "?string"),
                ("buttonText", "?string"),
                ("multiline", "?boolean"),
                ("rows", "?number"),
                ("disabled", "?boolean"),
                ("oncf-submit", "?any"),
                ("oncf-input", "?any"),
            ],
        ),
    ] {
        components.insert(
            name,
            Component {
                element,
                attributes: attributes.into_iter().collect(),
            },
        );
    }
    let mut standard: Names<Names<Operation>> = Names::new();
    // Positional signatures use n (number), i (bigint), s (string), q (boolean),
    // r (string or regex), k (key), t (element), c (concat input),
    // f (callback), N (number or undefined), v (inferred value), b (bytes),
    // o (constant options). A suffix ? or * controls arity.
    // A missing library ID denotes a compiler intrinsic.
    for (owner, name, signature, writes, op) in [
        ("String", "length", ":number", false, Some(Op::StringLength)),
        ("String", "at", "n:string?", false, Some(Op::StringAt)),
        (
            "String",
            "charAt",
            "n:string",
            false,
            Some(Op::StringCharAt),
        ),
        (
            "String",
            "charCodeAt",
            "n:number",
            false,
            Some(Op::StringCharCodeAt),
        ),
        (
            "String",
            "codePointAt",
            "n:number?",
            false,
            Some(Op::StringCodePointAt),
        ),
        (
            "String",
            "slice",
            "n?n?:string",
            false,
            Some(Op::StringSlice),
        ),
        (
            "String",
            "substring",
            "nn?:string",
            false,
            Some(Op::StringSubstring),
        ),
        (
            "String",
            "indexOf",
            "sn?:number",
            false,
            Some(Op::StringIndexOf),
        ),
        (
            "String",
            "lastIndexOf",
            "sn?:number",
            false,
            Some(Op::StringLastIndexOf),
        ),
        (
            "String",
            "includes",
            "sn?:boolean",
            false,
            Some(Op::StringIncludes),
        ),
        (
            "String",
            "startsWith",
            "sn?:boolean",
            false,
            Some(Op::StringStartsWith),
        ),
        (
            "String",
            "endsWith",
            "sn?:boolean",
            false,
            Some(Op::StringEndsWith),
        ),
        ("String", "trim", ":string", false, Some(Op::StringTrim)),
        (
            "String",
            "trimStart",
            ":string",
            false,
            Some(Op::StringTrimStart),
        ),
        (
            "String",
            "trimEnd",
            ":string",
            false,
            Some(Op::StringTrimEnd),
        ),
        (
            "String",
            "toLowerCase",
            ":string",
            false,
            Some(Op::StringLowerCase),
        ),
        (
            "String",
            "toUpperCase",
            ":string",
            false,
            Some(Op::StringUpperCase),
        ),
        (
            "String",
            "padStart",
            "ns?:string",
            false,
            Some(Op::StringPadStart),
        ),
        (
            "String",
            "padEnd",
            "ns?:string",
            false,
            Some(Op::StringPadEnd),
        ),
        (
            "String",
            "repeat",
            "n:string",
            false,
            Some(Op::StringRepeat),
        ),
        (
            "String",
            "concat",
            "s*:string",
            false,
            Some(Op::StringConcat),
        ),
        (
            "String",
            "split",
            "r?n?:strings",
            false,
            Some(Op::StringSplit),
        ),
        (
            "String",
            "replace",
            "rs:string",
            false,
            Some(Op::StringReplace),
        ),
        (
            "String",
            "replaceAll",
            "rs:string",
            false,
            Some(Op::StringReplaceAll),
        ),
        ("String", "match", "r:matches", false, Some(Op::RegExpMatch)),
        (
            "String",
            "matchAll",
            "r:matches",
            false,
            Some(Op::RegExpMatchAll),
        ),
        (
            "String",
            "search",
            "r:number",
            false,
            Some(Op::RegExpSearch),
        ),
        (
            "String",
            "normalize",
            "s?:string",
            false,
            Some(Op::StringNormalize),
        ),
        ("RegExp", "test", "s:boolean", false, Some(Op::RegExpTest)),
        ("RegExp", "exec", "s:matches", false, Some(Op::RegExpExec)),
        (
            "Number",
            "toFixed",
            "n?:string",
            false,
            Some(Op::NumberToFixed),
        ),
        (
            "Number",
            "toString",
            "n?:string",
            false,
            Some(Op::NumberToString),
        ),
        (
            "NumberConstructor",
            "isFinite",
            "N:boolean",
            false,
            Some(Op::NumberIsFinite),
        ),
        (
            "NumberConstructor",
            "isInteger",
            "N:boolean",
            false,
            Some(Op::NumberIsInteger),
        ),
        (
            "NumberConstructor",
            "isNaN",
            "N:boolean",
            false,
            Some(Op::NumberIsNaN),
        ),
        (
            "NumberConstructor",
            "isSafeInteger",
            "N:boolean",
            false,
            Some(Op::NumberIsSafeInteger),
        ),
        (
            "NumberConstructor",
            "parseFloat",
            "s:number",
            false,
            Some(Op::NumberParseFloat),
        ),
        (
            "NumberConstructor",
            "parseInt",
            "sn:number",
            false,
            Some(Op::NumberParseInt),
        ),
        ("BigInt", "asIntN", "ni:bigint", false, Some(Op::IntAsInt64)),
        (
            "TimeZone",
            "name",
            "s:string?",
            false,
            Some(Op::TimeZoneName),
        ),
        (
            "TimeZone",
            "offset",
            "sn:number?",
            false,
            Some(Op::TimeZoneOffset),
        ),
        (
            "TimeZone",
            "instant",
            "snq:number?",
            false,
            Some(Op::TimeZoneInstant),
        ),
        ("Math", "abs", "n:number", false, Some(Op::MathAbs)),
        ("Math", "ceil", "n:number", false, Some(Op::MathCeil)),
        ("Math", "floor", "n:number", false, Some(Op::MathFloor)),
        ("Math", "round", "n:number", false, Some(Op::MathRound)),
        ("Math", "trunc", "n:number", false, Some(Op::MathTrunc)),
        ("Math", "sign", "n:number", false, Some(Op::MathSign)),
        ("Math", "sqrt", "n:number", false, Some(Op::MathSqrt)),
        ("Math", "exp", "n:number", false, Some(Op::MathExp)),
        ("Math", "log", "n:number", false, Some(Op::MathLog)),
        ("Math", "log2", "n:number", false, Some(Op::MathLog2)),
        ("Math", "log10", "n:number", false, Some(Op::MathLog10)),
        ("Math", "pow", "nn:number", false, Some(Op::MathPower)),
        ("Math", "min", "n*:number", false, Some(Op::MathMin)),
        ("Math", "max", "n*:number", false, Some(Op::MathMax)),
        ("Math", "hypot", "n*:number", false, Some(Op::MathHypot)),
        ("Array", "length", ":number", false, Some(Op::ArrayLength)),
        ("Array", "at", "n:item?", false, Some(Op::ArrayAt)),
        ("Array", "push", "t*:number", true, Some(Op::ArrayPush)),
        ("Array", "pop", ":item?", true, Some(Op::ArrayPop)),
        ("Array", "shift", ":item?", true, Some(Op::ArrayShift)),
        (
            "Array",
            "unshift",
            "t*:number",
            true,
            Some(Op::ArrayUnshift),
        ),
        (
            "Array",
            "splice",
            "nn?t*:array",
            true,
            Some(Op::ArraySplice),
        ),
        ("Array", "sort", "f?:array", true, Some(Op::ArraySort)),
        ("Array", "reverse", ":array", true, Some(Op::ArrayReverse)),
        ("Array", "fill", "tn?n?:array", true, Some(Op::ArrayFill)),
        ("Array", "slice", "n?n?:array", false, Some(Op::ArraySlice)),
        ("Array", "concat", "c*:array", false, Some(Op::ArrayConcat)),
        (
            "Array",
            "includes",
            "tn?:boolean",
            false,
            Some(Op::ArrayIncludes),
        ),
        (
            "Array",
            "indexOf",
            "tn?:number",
            false,
            Some(Op::ArrayIndexOf),
        ),
        (
            "Array",
            "lastIndexOf",
            "tn?:number",
            false,
            Some(Op::ArrayLastIndexOf),
        ),
        ("Array", "find", "f:item?", false, None),
        ("Array", "findLast", "f:item?", false, None),
        ("Array", "findIndex", "f:number", false, None),
        ("Array", "findLastIndex", "f:number", false, None),
        ("Array", "some", "f:boolean", false, None),
        ("Array", "every", "f:boolean", false, None),
        ("Array", "filter", "f:array", false, None),
        ("Array", "map", "f:mapped", false, None),
        ("Array", "flatMap", "f:flatMapped", false, None),
        ("Array", "flat", "n?:flat", false, Some(Op::ArrayFlat)),
        ("Array", "reduce", "fv?:acc", false, None),
        ("Array", "reduceRight", "fv?:acc", false, None),
        ("Array", "forEach", "f:void", false, None),
        ("Array", "join", "s?:string", false, Some(Op::ArrayJoin)),
        (
            "Array",
            "toSorted",
            "f?:array",
            false,
            Some(Op::ArrayToSorted),
        ),
        (
            "Array",
            "toReversed",
            ":array",
            false,
            Some(Op::ArrayToReversed),
        ),
        (
            "Array",
            "toSpliced",
            "nn?t*:array",
            false,
            Some(Op::ArrayToSpliced),
        ),
        ("Array", "with", "nt:array", false, Some(Op::ArrayWith)),
        (
            "Array",
            "entries",
            ":entries",
            false,
            Some(Op::ArrayEntries),
        ),
        ("Array", "keys", ":keys", false, Some(Op::ArrayKeys)),
        ("Array", "values", ":values", false, Some(Op::ArrayValues)),
        ("Map", "get", "k:item?", false, None),
        ("Map", "set", "kt:self", true, None),
        ("Map", "has", "k:boolean", false, None),
        ("Map", "delete", "k:boolean", true, None),
        ("Map", "size", ":number", false, None),
        ("Map", "keys", ":keys", false, None),
        ("Map", "values", ":values", false, None),
        ("Map", "entries", ":entries", false, None),
        ("Set", "add", "t:self", true, None),
        ("Set", "has", "t:boolean", false, None),
        ("Set", "delete", "t:boolean", true, None),
        ("Set", "size", ":number", false, None),
        ("Set", "keys", ":keys", false, None),
        ("Set", "values", ":values", false, None),
        ("Set", "entries", ":entries", false, None),
        ("ArrayConstructor", "from", "vf?:mapped", false, None),
        ("Object", "assign", "vv:self", true, Some(Op::RecordAssign)),
        ("Object", "keys", "v:strings", false, Some(Op::RecordKeys)),
        (
            "Object",
            "values",
            "v:values",
            false,
            Some(Op::RecordValues),
        ),
        (
            "Object",
            "entries",
            "v:entries",
            false,
            Some(Op::RecordEntries),
        ),
        (
            "Uint8Array",
            "fromBase64",
            "so?:bytes",
            false,
            Some(Op::BytesFromBase64),
        ),
        (
            "Uint8Array",
            "fromHex",
            "s:bytes",
            false,
            Some(Op::BytesFromHex),
        ),
        (
            "Bytes",
            "toBase64",
            "o?:string",
            false,
            Some(Op::BytesToBase64),
        ),
        ("Bytes", "toHex", ":string", false, Some(Op::BytesToHex)),
        (
            "TextEncoder",
            "encode",
            "s:bytes",
            false,
            Some(Op::BytesFromText),
        ),
        (
            "TextDecoder",
            "decode",
            "b:string",
            false,
            Some(Op::BytesToText),
        ),
        ("JSON", "parse", "s:decoded", false, None),
        ("JSON", "stringify", "v:string", false, None),
    ] {
        standard.entry(owner).or_default().insert(
            name,
            Operation {
                signature,
                writes,
                library: op.map(|id| id as u32),
            },
        );
    }
    let mut writes = vec!["Row.assign".into()];
    for (owner, methods) in &members {
        for (name, m) in methods {
            if m.writes {
                writes.push(format!("{owner}.{name}"));
            }
        }
    }
    writes.sort();
    Table {
        exports,
        members,
        components,
        native: "article aside blockquote div h1 h2 h3 h4 h5 h6 li nav ol p section span ul button form textarea img audio video input label a main header footer strong em b i code pre small br hr table thead tbody tr td th select option details summary time progress svg path circle rect line g ellipse polyline polygon".split_whitespace().collect(),
        standard,
        writes,
    }
}

/// Public fields shared by type checking and dialog projection.
pub(crate) const DIALOG_FIELDS: [&str; 2] = [stringify!(messages), stringify!(pending)];
