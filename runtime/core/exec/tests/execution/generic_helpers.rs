//! Calls each generic function with several type arguments in one program, and
//! compares the engine with the reference interpreter. The expected texts are
//! the results of the same source in JavaScript.

use super::loops::check_with;

const TEST: &str = "function test<T>(a: T): string { return a ? 'yes' : 'no'; }";

#[test]
fn each_call_reads_its_argument_as_its_own_type() {
    for (body, expected) in [
        (
            "log += test<string | null>(null) + test<number>(1);",
            "noyes",
        ),
        (
            "log += test<number>(1) + test<string | null>(null);",
            "yesno",
        ),
        (
            "log += test<string | null>(null) + test<number[]>([]);",
            "noyes",
        ),
        (
            "log += test<number[]>([]) + test<string | null>(null);",
            "yesno",
        ),
        (
            "log += test<string | null>(null) + test<string | null>('a') + test<string>('') + test<string>('a');",
            "noyesnoyes",
        ),
        (
            "log += test<string>('a') + test<string>('') + test<string | null>('a') + test<string | null>(null);",
            "yesnoyesno",
        ),
        // A value that is absent is not `null`.
        (
            "const none: number | undefined = [1].at(1); log += test<number | undefined>(none) + test<string>('a') + test<number | undefined>(2);",
            "noyesyes",
        ),
        // The compiler finds the type arguments.
        (
            "const none: string | null = null; log += test(none) + test(1) + test('') + test([0]) + test(false);",
            "noyesnoyesno",
        ),
        // A callback and a loop repeat the calls.
        (
            "const word = (n: number): string => test<string | null>(n > 0 ? 'a' : null) + test<number>(n); log += word(0) + word(1);",
            "nonoyesyes",
        ),
        (
            "const words: (string | null)[] = [null, 'a']; const found = words.map((w) => test<string | null>(w) + test<number>(1)); log += (found.at(0) ?? '') + (found.at(1) ?? '');",
            "noyesyesyes",
        ),
        (
            "const words: (string | null)[] = [null, 'a']; for (const w of words) { log += test<string | null>(w); for (const n of [0, 1]) { if (n === 0) continue; log += test<string | null>(w) + test<number>(n); } }",
            "nonoyesyesyesyes",
        ),
    ] {
        check_with(TEST, body, expected);
    }
}

#[test]
fn a_field_has_the_type_of_the_argument_and_not_of_the_bound() {
    for (helper, body, expected) in [
        (
            "function known<T extends { n: number | null }>(a: T): string { return a.n === null ? 'none' : 'some'; }",
            "const three: { n: number | null } = { n: 3 }; log += known<{ m: string; n: number | null }>({ m: 'a', n: null }) + known<{ n: number | null }>(three) + known<{ n: null }>({ n: null });",
            "nonesomenone",
        ),
        (
            "function known<T extends string | null>(a: T): string { return a ? 'some' : 'none'; }",
            "const word: string | null = 'a'; log += known<string>('b') + known<string | null>(word) + known<null>(null);",
            "somesomenone",
        ),
        (
            "function count<T extends { n?: number }>(a: T): string { return digit(a.n ?? 7); }",
            "const none: { n?: number } = {}; log += count<{ n?: number }>(none) + count<{ m: string; n?: number }>({ m: 'a', n: 2 }) + count<{ n: number }>({ n: 1 });",
            "721",
        ),
    ] {
        check_with(helper, body, expected);
    }
}

#[test]
fn a_generic_function_has_variables_and_results_of_its_type_arguments() {
    for (helper, body, expected) in [
        (
            "function last<T>(xs: readonly T[], none: T): T { let out = none; for (const x of xs) out = x; return out; }",
            "log += last<string>(['a', 'b'], '-') + digit(last<number>([1, 2], 9)) + (last<string | null>(['a', null], 'z') === null ? 'null' : 'text');",
            "b2null",
        ),
        (
            "function last<T>(xs: readonly T[], none: T): T { let out: T = none; for (const x of xs) { const next: T = x; out = next; } return out; }",
            "log += (last<string | null>(['a', null], 'z') === null ? 'null' : 'text') + last<string>(['a', 'b'], '-') + digit(last<number>([1, 2], 9));",
            "nullb2",
        ),
        (
            "function list<T>(a: T): T[] { const out: T[] = []; out.push(a); return out; }",
            "log += (list<string>('a').at(0) ?? '') + digit(list<number>(1).at(0) ?? 9);",
            "a1",
        ),
        (
            "function box<T>(a: T): { more: string; value: T } { return { more: '+', value: a }; }",
            "log += box<string>('a').value + digit(box<number>(2).value) + (box<string | null>(null).value === null ? 'null' : 'text');",
            "a2null",
        ),
        (
            "function swap<A, B>(p: readonly [A, B]): [B, A] { return [p[1], p[0]]; }",
            "const [a, b] = swap<string, number>(['a', 1]); const [c, d] = swap<number, string>([2, 'b']); log += digit(a) + b + c + digit(d);",
            "1ab2",
        ),
        (
            "function or<T>(a: T | null, b: T): T { return a === null ? b : a; }",
            "log += or<string>(null, 'a') + digit(or<number>(null, 3)) + or<string>('b', 'a') + digit(or<number>(0, 3));",
            "a3b0",
        ),
    ] {
        check_with(helper, body, expected);
    }
}

#[test]
fn a_generic_function_calls_others_with_its_own_type_arguments() {
    let inner = "function inner<T>(a: T): string { return a ? 'yes' : 'no'; }";
    let outer = "function outer<T>(a: T): string { return '[' + inner<T | null>(null) + inner<T>(a) + inner([a]) + ']'; }";
    let body = "log += outer<string | null>(null) + inner<boolean>(false) + outer<number>(1) + outer<string>('a');";
    let expected = "[nonoyes]no[noyesyes][noyesyes]";
    check_with(&format!("{inner}{outer}"), body, expected);
    check_with(&format!("{outer}{inner}"), body, expected);
}

#[test]
fn a_default_type_argument_does_not_decide_the_type_of_a_call() {
    for (helper, body, expected) in [
        (
            "function test<T = string | null>(a: T): string { return a ? 'yes' : 'no'; }",
            "log += test<string | null>(null) + test<number>(1) + test(2) + test('');",
            "noyesyesno",
        ),
        (
            "interface Box<T = string | null> { value: T } function open<T>(b: Box<T>): string { return b.value ? 'yes' : 'no'; }",
            "log += open<string | null>({ value: null }) + open<number>({ value: 1 }) + open<string>({ value: '' });",
            "noyesno",
        ),
    ] {
        check_with(helper, body, expected);
    }
}
