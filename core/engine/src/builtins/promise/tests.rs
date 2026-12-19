use crate::{TestAction, run_test_actions};
use indoc::indoc;

#[test]
fn promise() {
    run_test_actions([
        TestAction::run(indoc! {r#"
                    let count = 0;
                    const promise = new Promise((resolve, reject) => {
                        count += 1;
                        resolve(undefined);
                    }).then((_) => (count += 1));
                    count += 1;
                "#}),
        TestAction::assert_eq("count", 2),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert_eq("count", 3),
    ]);
}

#[test]
fn promise_all_resolves_values() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var values = [];
            var p = Promise.all([Promise.resolve(1), Promise.resolve(2)]);
            p.then(v => { values = v; });
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert_eq("values.length", 2),
        TestAction::assert_eq("values[0]", 1),
        TestAction::assert_eq("values[1]", 2),
    ]);
}

#[test]
fn promise_all_rejects() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var err = null;
            var p = Promise.all([Promise.resolve(1), Promise.reject(2)]);
            p.catch(e => { err = e; });
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert_eq("err", 2),
    ]);
}

#[test]
fn promise_any_resolves_first_success() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var val = null;
            var p = Promise.any([Promise.reject(1), Promise.resolve(2)]);
            p.then(v => { val = v; });
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert_eq("val", 2),
    ]);
}

#[test]
fn promise_all_settled_resolves_results() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var values = [];
            Promise.allSettled([
                Promise.resolve(1),
                Promise.reject(2)
            ]).then(results => {
                values = [
                    results[0].status,
                    results[0].value,
                    results[1].status,
                    results[1].reason
                ];
            });
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert_eq("values[0]", crate::js_string!("fulfilled")),
        TestAction::assert_eq("values[1]", 1),
        TestAction::assert_eq("values[2]", crate::js_string!("rejected")),
        TestAction::assert_eq("values[3]", 2),
    ]);
}

#[test]
fn promise_race_resolves_first() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            var val = null;
            Promise.race([
                Promise.resolve(10),
                Promise.resolve(20)
            ]).then(v => { val = v; });
        "#}),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert_eq("val", 10),
    ]);
}

#[test]
fn internal_reactions_ignore_constructor_and_propagate_results() {
    use crate::builtins::promise::PromiseState;
    use crate::object::builtins::{JsFunction, JsPromise};
    use crate::{Context, JsValue, Source};
    let cx = &mut Context::default();
    let promise = cx
        .eval(Source::from_bytes(
            r#"
        globalThis.order = [];
        const p = Promise.resolve(4);
        Object.defineProperty(p, 'constructor', {get(){throw new Error('constructor accessed')}});
        p
    "#,
        ))
        .unwrap();
    let promise = JsPromise::from_object(promise.as_object().unwrap()).unwrap();
    let handler = cx
        .eval(Source::from_bytes(
            r#"
        value => {order.push(value);return {then(resolve){resolve(value + 1)}}}
    "#,
        ))
        .unwrap();
    let handler = JsFunction::from_object(handler.as_object().unwrap()).unwrap();
    let result = promise.then_internal(Some(handler), None, cx);
    assert!(matches!(result.state(), PromiseState::Pending));
    cx.run_jobs().unwrap();
    assert_eq!(result.state(), PromiseState::Fulfilled(5.into()));
    let (rejected, resolvers) = JsPromise::new_pending(cx);
    let propagated = rejected.then_internal(None, None, cx);
    resolvers
        .reject
        .call(&JsValue::undefined(), &[7.into()], cx)
        .unwrap();
    cx.run_jobs().unwrap();
    assert_eq!(propagated.state(), PromiseState::Rejected(7.into()));
}

#[test]
fn then_observes_species_before_creating_a_pending_result() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            const log = [];
            const source = Promise.resolve(1);
            let species = Promise;
            source.constructor = { get [Symbol.species]() {
                log.push("species");
                return species;
            }};
            const result = source.then(value => ({
                then(resolve, reject) { resolve(value + 1); reject(42); }
            }));
            result.then(value => log.push(value));
            species = new Proxy(Promise, {
                construct(target, args) {
                    log.push("construct");
                    return new target(...args);
                }
            });
            source.then(() => log.push("reaction"));
        "#}),
        TestAction::assert("Object.getPrototypeOf(result) === Promise.prototype"),
        TestAction::assert("log.join() === 'species,species,construct'"),
        TestAction::inspect_context(|ctx| ctx.run_jobs().unwrap()),
        TestAction::assert("log.join() === 'species,species,construct,reaction,2'"),
    ]);
}

#[test]
fn then_retains_construct_and_executor_limits() {
    for (depth, slots) in [(1, 100), (2, 100), (100, 4), (3, 5)] {
        let ctx = &mut crate::Context::default();
        let (source, _) = crate::object::JsPromise::new_pending(ctx);
        crate::JsObject::from(source.clone())
            .create_data_property_or_throw(
                crate::object::CONSTRUCTOR,
                crate::JsValue::undefined(),
                ctx,
            )
            .unwrap();
        ctx.runtime_limits_mut().set_recursion_limit(depth);
        ctx.runtime_limits_mut().set_stack_size_limit(slots);
        let result = super::Promise::inner_then(&source, None, None, ctx);
        let valid = if (depth, slots) == (3, 5) {
            result.is_ok()
        } else {
            result
                .as_ref()
                .is_err_and(|e| e.as_native().is_some_and(crate::JsNativeError::is_range))
        };
        assert!(valid, "depth {depth}, slots {slots}: {result:?}");
    }
}

#[test]
fn then_uses_the_species_realm() {
    let ctx = &mut crate::Context::default();
    let (source, _) = crate::object::JsPromise::new_pending(ctx);
    let other = ctx.create_realm().unwrap();
    let constructor = other.intrinsics().constructors().promise();
    crate::JsObject::from(source.clone())
        .create_data_property_or_throw(crate::object::CONSTRUCTOR, constructor.constructor(), ctx)
        .unwrap();
    let result = super::Promise::inner_then(&source, None, None, ctx).unwrap();
    assert_eq!(result.prototype(), Some(constructor.prototype()));
}

#[test]
fn pending_reactions_survive_collection_and_keep_subscription_order() {
    run_test_actions([
        TestAction::run(indoc! {r#"
            const log = [];
            let fulfill, reject;
            const a = new Promise(resolve => fulfill = resolve);
            const b = new Promise((_, fail) => reject = fail);
            const wrong = () => log.push("wrong");
            a.then(value => {
                log.push("a" + value);
                a.then(() => log.push("late"));
                return value + 1;
            }, wrong).then(value => log.push("child" + value));
            a.then(value => log.push("b" + value), wrong);
            b.then(wrong, reason => log.push("c" + reason));
            b.then().catch(reason => log.push("forward" + reason));
        "#}),
        TestAction::inspect_context(|_| boa_gc::force_collect()),
        TestAction::run("fulfill(1); reject(3);"),
        TestAction::assert("log.length === 0"),
        TestAction::inspect_context(|ctx| {
            boa_gc::force_collect();
            ctx.run_jobs().unwrap();
        }),
        TestAction::assert("log.join() === 'a1,b1,c3,late,child2,forward3'"),
    ]);
}

#[test]
fn pending_handlers_create_both_callbacks_and_mark_rejections_handled() {
    use super::{OperationType, Promise};
    use crate::{
        Context, Source,
        context::HostHooks,
        job::JobCallback,
        object::{JsFunction, JsObject},
    };
    use std::{
        cell::{Cell, RefCell},
        rc::Rc,
    };

    #[derive(Default)]
    struct Hooks {
        callbacks: Cell<usize>,
        operations: RefCell<Vec<OperationType>>,
    }

    impl HostHooks for Hooks {
        fn make_job_callback(&self, callback: JsFunction, _: &mut Context) -> JobCallback {
            self.callbacks.set(self.callbacks.get() + 1);
            JobCallback::new(callback, ())
        }

        fn promise_rejection_tracker(
            &self,
            promise: &JsObject<Promise>,
            operation: OperationType,
            _: &mut Context,
        ) {
            assert!(promise.borrow().data().state.as_rejected().is_some());
            self.operations.borrow_mut().push(operation);
        }
    }

    let hooks = Rc::new(Hooks::default());
    let mut ctx = Context::builder()
        .host_hooks(hooks.clone())
        .build()
        .unwrap();
    ctx.eval(Source::from_bytes(
        "let fail; new Promise((_, r) => fail = r).then(() => 1, () => 2)",
    ))
    .unwrap();
    assert_eq!(hooks.callbacks.get(), 2);
    ctx.eval(Source::from_bytes("fail(0)")).unwrap();
    assert!(hooks.operations.borrow().is_empty());
    ctx.eval(Source::from_bytes("Promise.reject(1).catch(() => 3)"))
        .unwrap();
    assert_eq!(
        *hooks.operations.borrow(),
        [OperationType::Reject, OperationType::Handle]
    );
    ctx.run_jobs().unwrap();
}

#[test]
fn host_enqueue_observes_the_settled_source() {
    use super::PromiseState;
    use crate::{
        Context, JsResult, JsValue,
        job::{Job, JobExecutor},
        object::JsPromise,
    };
    use std::{cell::RefCell, rc::Rc};

    #[derive(Default)]
    struct Inspect(RefCell<Option<JsPromise>>);

    impl JobExecutor for Inspect {
        fn enqueue_job(self: Rc<Self>, _: Job, _: &mut Context) {
            let source = self.0.take().unwrap();
            assert_ne!(source.state(), PromiseState::Pending);
        }

        fn run_jobs(self: Rc<Self>, _: &mut Context) -> JsResult<()> {
            Ok(())
        }
    }

    let executor = Rc::new(Inspect::default());
    let ctx = &mut Context::builder()
        .job_executor(executor.clone())
        .build()
        .unwrap();
    for fulfill in [true, false] {
        let (source, functions) = JsPromise::new_pending(ctx);
        source.then(None, None, ctx).unwrap();
        executor.0.replace(Some(source));
        let settle = if fulfill {
            functions.resolve
        } else {
            functions.reject
        };
        settle.call(&JsValue::undefined(), &[], ctx).unwrap();
        assert!(executor.0.borrow().is_none());
    }
}
