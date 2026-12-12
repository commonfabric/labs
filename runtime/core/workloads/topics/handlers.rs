//! Handlers for filing and discussing topics.

use commonfabric_core_verify::BootstrapLibraryOp;

use super::*;

const SUBJECT: FieldId = FieldId(0);
const CONTENT: FieldId = FieldId(1);
const EXTRA: FieldId = FieldId(2);
const CAPTION_ARG: FieldId = FieldId(3);
const ARGUMENT: ValueId = ValueId(0);

impl Board {
    pub(super) fn handlers(&self, builder: &mut PlanBuilder) {
        let empty = row_type(builder, &[]);
        let mut initialize = Body::new(vec![empty]);
        let zero = initialize.constant(self.int, self.zero);
        initialize.create(
            self.counters,
            INITIALIZE,
            &[(LAST_NUMBER, zero), (FILED_COUNT, zero)],
        );
        initialize.handler(builder, INITIALIZE, "initializeCounters");

        self.file(builder, false);
        self.file(builder, true);
        for (handler, name, field) in [
            (UPDATE_TOPIC, "updateTopic", TITLE),
            (UPDATE_BODY, "updateBody", BODY),
        ] {
            let arg = row_type(
                builder,
                &[(SUBJECT, self.topics.reference), (CONTENT, self.text)],
            );
            let mut body = Body::new(vec![arg]);
            let target = self.target(&mut body, self.topics);
            let mut value = body.get(ARGUMENT, CONTENT, self.text);
            if field == TITLE {
                value = self.nonblank(builder, &mut body, value, "A topic needs a title.");
            }
            body.set(self.topics, target, field, value);
            self.touch(&mut body, target);
            body.handler(builder, handler, name);
        }

        let arg = row_type(
            builder,
            &[(SUBJECT, self.topics.reference), (CONTENT, self.text)],
        );
        let mut comment = Body::new(vec![arg]);
        let topic = self.target(&mut comment, self.topics);
        let text = comment.get(ARGUMENT, CONTENT, self.text);
        let text = self.nonblank(builder, &mut comment, text, "A comment needs text.");
        let time = self.touch(&mut comment, topic);
        let author = comment.context(self.principal, ContextValue::Principal);
        comment.create(
            self.comments,
            COMMENT,
            &[
                (COMMENT_TOPIC, topic),
                (COMMENT_TEXT, text),
                (FILED, time),
                (AUTHOR, author),
            ],
        );
        self.change_comment_count(&mut comment, topic, Arithmetic::Add);
        comment.handler(builder, COMMENT, "comment");

        let arg = row_type(
            builder,
            &[
                (SUBJECT, self.topics.reference),
                (CONTENT, self.text),
                (EXTRA, self.text),
                (CAPTION_ARG, self.text),
            ],
        );
        let mut link = Body::new(vec![arg]);
        let topic = self.target(&mut link, self.topics);
        let url = link.get(ARGUMENT, CONTENT, self.text);
        let kind = link.get(ARGUMENT, EXTRA, self.text);
        let caption = link.get(ARGUMENT, CAPTION_ARG, self.text);
        let time = self.touch(&mut link, topic);
        let author = link.context(self.principal, ContextValue::Principal);
        link.create(
            self.links,
            LINK,
            &[
                (LINK_TOPIC, topic),
                (URL, url),
                (LINK_KIND, kind),
                (CAPTION, caption),
                (FILED, time),
                (AUTHOR, author),
            ],
        );
        link.handler(builder, LINK, "link");

        let arg = row_type(
            builder,
            &[
                (SUBJECT, self.topics.reference),
                (CONTENT, self.topics.reference),
            ],
        );
        let mut mention = Body::new(vec![arg]);
        let source_ref = mention.get(ARGUMENT, SUBJECT, self.topics.reference);
        let target_ref = mention.get(ARGUMENT, CONTENT, self.topics.reference);
        let source = mention.resolve(self.topics, source_ref);
        let target = mention.resolve(self.topics, target_ref);
        let source_number = mention.read(self.topics, source, NUMBER, self.int);
        let target_number = mention.read(self.topics, target, NUMBER, self.int);
        mention.create(
            self.mentions,
            MENTION,
            &[
                (SOURCE, source),
                (TARGET, target),
                (SOURCE_NUMBER, source_number),
                (TARGET_NUMBER, target_number),
            ],
        );
        mention.handler(builder, MENTION, "mention");

        for (relation, handler, name, topic_field) in [
            (
                self.comments,
                RETRACT_COMMENT,
                "retractComment",
                Some(COMMENT_TOPIC),
            ),
            (self.links, RETRACT_LINK, "retractLink", Some(LINK_TOPIC)),
            (self.mentions, RETRACT_MENTION, "retractMention", None),
        ] {
            let arg = row_type(builder, &[(SUBJECT, relation.reference)]);
            let mut body = Body::new(vec![arg]);
            let target = self.target(&mut body, relation);
            if let Some(field) = topic_field {
                let topic = body.read(relation, target, field, self.topics.reference);
                let topic = body.resolve(self.topics, topic);
                self.touch(&mut body, topic);
                if relation.id == COMMENTS {
                    self.change_comment_count(&mut body, topic, Arithmetic::Subtract);
                }
            }
            body.remove(relation, target);
            body.handler(builder, handler, name);
        }
    }

    fn nonblank(
        &self,
        builder: &mut PlanBuilder,
        body: &mut Body,
        value: ValueId,
        message: &str,
    ) -> ValueId {
        let number = builder.ty(TypeDef::Number);
        let zero = body.constant(number, builder.constant(Value::Number(0.0f64.to_bits())));
        let trimmed = body.value(
            self.text,
            Operation::Library {
                op: LibraryOpId(BootstrapLibraryOp::StringTrim as u32),
                arguments: vec![value],
                regex: None,
            },
        );
        let size = body.value(
            number,
            Operation::Library {
                op: LibraryOpId(BootstrapLibraryOp::StringLength as u32),
                arguments: vec![trimmed],
                regex: None,
            },
        );
        let empty = body.value(
            self.boolean,
            Operation::NumberCompare {
                op: Comparison::Equal,
                left: size,
                right: zero,
            },
        );
        let reason = builder.constant(Value::String(message.encode_utf16().collect()));
        let reason = body.constant(self.text, reason);
        body.emit(Operation::If {
            condition: empty,
            yes: Box::new(Arm {
                arguments: vec![reason],
                body: Block {
                    parameters: vec![self.text],
                    result: None,
                    instructions: vec![],
                    exit: Exit::Fault { reason: ValueId(0) },
                },
            }),
            no: Box::new(Arm {
                arguments: vec![],
                body: Block {
                    parameters: vec![],
                    result: None,
                    instructions: vec![],
                    exit: Exit::Yield { value: None },
                },
            }),
        });
        trimmed
    }

    fn target(&self, body: &mut Body, relation: Relation) -> ValueId {
        let input = body.get(ARGUMENT, SUBJECT, relation.reference);
        body.resolve(relation, input)
    }

    fn touch(&self, body: &mut Body, topic: ValueId) -> ValueId {
        let now = body.context(self.time, ContextValue::Time);
        body.set(self.topics, topic, ACTIVITY_AT, now);
        now
    }

    fn change_comment_count(&self, body: &mut Body, topic: ValueId, op: Arithmetic) {
        let count = body.read(self.topics, topic, COMMENT_COUNT, self.int);
        let one = body.constant(self.int, self.one);
        let next = body.arithmetic(self.int, op, count, one);
        body.set(self.topics, topic, COMMENT_COUNT, next);
    }

    fn file(&self, builder: &mut PlanBuilder, restricted: bool) {
        let subject = if restricted {
            self.int
        } else {
            self.counters.reference
        };
        let arg = row_type(
            builder,
            &[(SUBJECT, subject), (CONTENT, self.text), (EXTRA, self.text)],
        );
        let mut body = Body::new(vec![arg]);
        let title = body.get(ARGUMENT, CONTENT, self.text);
        let title = self.nonblank(builder, &mut body, title, "A topic needs a title.");
        let content = body.get(ARGUMENT, EXTRA, self.text);
        let subject = body.get(ARGUMENT, SUBJECT, subject);
        let number = if restricted {
            subject
        } else {
            let state = body.resolve(self.counters, subject);
            let one = body.constant(self.int, self.one);
            let previous = body.read(self.counters, state, LAST_NUMBER, self.int);
            let next = body.arithmetic(self.int, Arithmetic::Add, previous, one);
            let count = body.read(self.counters, state, FILED_COUNT, self.int);
            let count = body.arithmetic(self.int, Arithmetic::Add, count, one);
            body.set(self.counters, state, LAST_NUMBER, next);
            body.set(self.counters, state, FILED_COUNT, count);
            next
        };
        let now = body.context(self.time, ContextValue::Time);
        let author = body.context(self.principal, ContextValue::Principal);
        let zero = body.constant(self.int, self.zero);
        let (id, name) = if restricted {
            (FILE_RESTRICTED, "fileRestricted")
        } else {
            (FILE, "file")
        };
        body.create(
            self.topics,
            id,
            &[
                (NUMBER, number),
                (TITLE, title),
                (BODY, content),
                (FILED, now),
                (ACTIVITY_AT, now),
                (COMMENT_COUNT, zero),
                (AUTHOR, author),
            ],
        );
        body.handler(builder, id, name);
    }
}
