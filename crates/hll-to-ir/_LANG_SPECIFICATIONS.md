# HLL Language Specification

HLL is a small systems language. Memory operations are explicit and deterministic: there
are no hidden conversions, no hidden ownership, and no hidden dispatch. This document
is the normative specification of the language the `hll-to-ir` front end implements.

## 1. Design principles

1. Pointers are always pointers. If a type contains `*`, it is a pointer type. There are no
   implicit conversions between `T` and `T*`.
2. Indexing and fields produce places, not pointers. `seq[i]` is an assignable element place
   of type `T`; `place.field` selects a field. `.` auto-dereferences exactly one pointer
   level, so a field of `p: T*` is `p.field`. Take an address explicitly with `&`.
3. `@` is reserved for a pointer's whole pointee. `@ptr` reads the entire pointee value and
   `@ptr = value` writes it. Ordinary array and field access never needs `@`.
4. No mutable primitive parameters. All parameters are pass-by-value; mutation of a caller's
   storage requires an explicit pointer parameter (`T*`) and `&` at the call site.

`&place` produces a pointer to a place; `&` rejects non-place temporaries (`&@ptr` is
invalid). Returning the address of a local (`return &x`) is a compile-time error.

## 2. Syntax and lexical conventions

| Feature | Rule |
|---------|------|
| Comments | Semicolon `;` starts a line comment and consumes the rest of the line. |
| Blocks | Brace-delimited `{ ... }`. Indentation is insignificant. |
| Statement termination | A newline terminates a complete statement. `;` is never a separator. |
| Continuation | A statement continues onto the next line when the current line cannot yet form a complete statement: it ends with a binary operator, a comma, or an open `(`/`[`/`{`. |
| Type annotations | `name: Type` (`:` always introduces a type, never a value). |
| Type casting | Postfix `expr as Type` only. There is no prefix `Type(value)` cast form. |
| Integer literals | Decimal, hexadecimal `0x1F`, or binary `0b1010`. |
| Digit separators | `_` may separate digits in any base (`0x8000_0000`, `1_000_000`). It is insignificant; a leading, trailing, or doubled `_` is rejected. |

### 2.1 Syntax examples

```hll
x: i32 = 42                ; explicitly typed declaration
y := 3.1415               ; inferred declaration (f64 from the literal)
z: i32 = 42               ; trailing comment
mask: u32 = 0b0000_1111   ; binary literal with digit separators
clear: u32 = ~mask        ; bitwise complement

; multi-line continuation: the first line ends on a binary operator
w: i32 = 1 + 2
    + 3

; explicit cast
ptr: i32* = 1000 as i32*
addr: i64 = ptr as i64
```

## 3. Type system and declarations

### 3.1 Primitive types

| Type | Description | Size | Default |
|------|-------------|------|---------|
| `i8`, `i16`, `i32`, `i64` | Signed integers | 1, 2, 4, 8 bytes | `0` |
| `u8`, `u16`, `u32`, `u64` | Unsigned integers | 1, 2, 4, 8 bytes | `0` |
| `f32`, `f64` | IEEE 754 floats | 4, 8 bytes | `0.0` |
| `bool` | Boolean | 1 byte | `false` |

### 3.2 Bindings

Declaration and assignment are syntactically separate, so `x = e` is never ambiguous:

| Form | Meaning |
|------|---------|
| `name: T = expr` | declare `name` with explicit type `T` |
| `name := expr` | declare `name`, inferring its type from `expr` |
| `name = expr` | assign to an existing `name` (never declares) |

Assigning a name that has not been declared is a compile-time error (this catches typos).
Inference (`:=`) is local: it never crosses a function boundary and uses only the resolved
type of the right-hand side, which must be a single concrete non-void type.

```hll
count: i32 = 10           ; explicit
total := count + 5        ; inferred i32
const MAX_SIZE = 100      ; compile-time constant
```

A `const` initializer is evaluated at compile time over integer, float, boolean, and
character values with the usual operators. Field access on a compile-time value (reaching
into a struct literal from a `const`) is intentionally not part of constant evaluation; use
a runtime binding for that.

### 3.3 Initialization and allocation

```hll
buffer: u8[16] = []       ; fixed array, zero-filled by the empty literal
values: i32[4] = [3, 5, 7, 11]
data_ptr: i32* = new(i32)        ; one element, zero-initialized
array_ptr: i32* = new(i32, 10)   ; N contiguous elements; N may be a runtime expression
```

- Every binding must have an initializer. The empty array literal `[]` zero-fills a fixed
  array; because `;` is a comment, no `[0; N]` repeat form exists, and a bare
  `buffer: u8[16]` (no initializer) is an error. `[]` carries no element type or length on
  its own, so it is only valid where the array type is known from the binding or
  destination; an `[]` in a context without an expected type is rejected.
- `new(T)` returns `T*` for a single element; `new(T, N)` returns `T*` for `N` elements. All
  heap allocations are zero-initialized. Every allocation needs a matching `free()` or
  `defer free()`; there is no garbage collection.

### 3.4 Compile-time layout reflection

`size_of<T>()` and `align_of<T>()` produce `u64` compile-time constants using the same RV64
layout calculation as aggregate lowering and typed pointer arithmetic. They accept exactly one
type argument and no value arguments. Primitive, pointer, function-pointer, fixed-array, slice,
anonymous-struct, named aggregate, dynamic-interface, and specialized generic aggregate types
are sized. An unresolved type is rejected rather than assigned a placeholder layout.

The IR layout contract uses one-byte alignment for `void`, sizes pointers and function pointers
at 8 bytes, and sizes slices at 16 bytes with 8-byte alignment. Array multiplication, field
placement, and final aggregate rounding are checked for `usize` overflow. Unresolved aliases,
by-value alias cycles, and arithmetic overflow are layout errors. HLL reflection additionally
rejects `void`, including an alias that resolves to `void`.

Aggregate fields are aligned individually and the final size is rounded up to the aggregate's
maximum field alignment. A slice and a dynamic-interface value are each a two-word wide value.
There is no runtime reflection metadata or emitted call for either intrinsic.

### 3.5 Strings and character literals

A string literal `"text"` is a `u8[]` slice (see 5.3): a `{ ptr: u8*, len: u64 }` fat
pointer over read-only bytes. Its `.ptr` and `.len` fields, indexing, iteration, and range
slicing all apply. Standard-library string APIs accept this slice representation directly.

```hll
name: u8[] = "Ada"
first: u8 = name[0]       ; bounds-checked element read
raw: u8* = name.ptr       ; raw pointer for a C-string API
```

A character literal `'c'` is an integer literal equal to the ascii byte of `c` (default type
`i32`), so `putc('A')` and `putc(65)` are identical. The escapes `\n \t \r \b \0 \\ \' \"`
are recognized; the body must be exactly one ascii character.

## 4. Pointer semantics

### 4.1 Core operations

| Operation | Syntax | Type rule | Example |
|-----------|--------|-----------|---------|
| Read whole pointee | `@ptr` | `T* -> T` | `val: i32 = @x_ptr` |
| Write whole pointee | `@ptr = val` | `T* <- T` | `@x_ptr = 42` |
| Address-of place | `&place` | `T -> T*` | `x_ptr: i32* = &x` |
| Allocate | `new(T)` / `new(T, N)` | `-> T*` | `p: Point* = new(Point)` |
| Deallocate | `free(ptr)` | `T* -> void` | `free(x_ptr)` |
| Cast | `expr as Type` | `S -> T` | `slot_ptr as u8*` |

### 4.2 Pointer arithmetic

- `T* + n` and `T* - n` are element-scaled: the offset advances by `n * sizeof(T)`. This
  agrees with `seq[i]`, so the two ways to reach element `i` mean the same thing.
- Byte arithmetic is expressed on `u8*`, where the element size is 1.
- Integer-minus-pointer and pointer-minus-pointer are invalid.
- `@(ptr + n)` reads the element `n` steps after `ptr`. Raw-pointer indexing `ptr[n]` is the
  element-place equivalent and is unchecked (slices add the bounds check; see 5.3).

## 5. Composite types

### 5.1 Arrays

A fixed array is `T[N]`. Indexing produces an assignable place of type `T`, element-scaled.
Use `&arr[i]` for the element's address; a fixed array does not silently decay to a pointer.

```hll
nums: i32[5] = [1, 2, 3, 4, 5]
nums[0] = 10                 ; write a place
first: i32 = nums[0]         ; read a place
addr: i32* = &nums[0]        ; explicit address
```

### 5.2 Structs

`struct` introduces a plain data type. `type` is reserved for aliases only.

```hll
struct Point {
    x: f32
    y: f32
}
```

Struct fields, enum variants and struct-literal fields are separated by a comma, a newline or
both. Entries on the same line need the comma; at the end of a line it is optional.

A struct literal is `.field = expr` pairs in braces, optionally prefixed by the type name. A
literal must set every field unless it ends with `..`, which zero-fills the fields it leaves
unnamed. The rule is the same for both forms, so an omission is never silent. Field order is
free; `:` never appears in a literal because it only introduces a type.

```hll
p := Point { .x = 1.0, .y = 2.0 }   ; named -- type explicit
q: Point = { .x = 1.0, .y = 2.0 }   ; contextual -- type from the annotation
@ptr = { .x = 3.0, .y = 4.0 }       ; contextual -- type from the lvalue
r: Point = { .x = 1.0, .. }         ; y is zero-filled
```

`..` must be the last entry, and it needs a known struct type: a literal with no type from an
annotation, destination, parameter, or return type is rejected.

Field access uses `.` and auto-dereferences one pointer level:

```hll
p.x = 3.0                ; p: Point        -- direct
r.x = 3.0                ; r: Point*       -- auto-dereferences r
whole: Point = @r        ; @ reads the whole pointee value
@r = p                   ; @ writes the whole pointee value
```

`@p.field` parses as `@(p.field)` (dereference a pointer stored in `field`); it is not
`(@p).field`, which is redundant because `p.field` already performs the one permitted member
auto-dereference.

### 5.3 Slices and ranges

A slice `T[]` is a bounds-checked, element-scaled fat pointer `{ ptr: T*, len: u64 }`.
Copying a slice copies only the fat pointer.

```hll
nums: i32[5] = [1, 2, 3, 4, 5]
view: i32[] = nums[1..4]     ; { &nums[1], 3 }, no copy
mid: i32 = view[0]           ; bounds-checked element read
mid_ptr: i32* = &view[0]     ; explicit element address
length: u64 = view.len
raw: i32[] = { .ptr = &nums[0], .len = 5 }
```

- `arr[a..b]` and `slice[a..b]` produce a half-open sub-slice; `..=` is inclusive; open
  endpoints default to `0` (start) and the source length (end).
- Slice indexing is element-scaled and bounds-checked against `.len`. An out-of-bounds access
  traps with a stable diagnostic code (see 7.4). Raw-pointer indexing is unchecked.
- A fixed array coerces to a slice via `arr[..]`, and implicitly where a `T[]` is expected.
- A context-typed `{ .ptr = pointer, .len = length }` literal constructs a slice directly. The
  pointer must be `T*` and the length must be `u64`; the compiler does not validate that the raw
  memory actually contains that many elements.

### 5.4 Destructuring

A returned (or stored) struct can be unpacked by a typed field pattern. Fields are matched by
name, so the listed order need not match the declaration, and listing a subset discards the
rest.

```hll
divide: (a: i32, b: i32) -> { quotient: i32, remainder: i32 } {
    return { .quotient = a / b, .remainder = a % b }
}

main: () -> i32 {
    s := divide(17, 5)               ; bind the whole struct
    { remainder: i32, quotient: i32 } = divide(17, 5)   ; by name, any order
    { quotient: i32 } = divide(17, 5)                   ; partial -- discard remainder
    return quotient - 3
}
```

Name-only destructuring uses `:=` and introduces inferred bindings, while typed destructuring
with `=` assigns existing places. Shorthand names select and bind the same field;
`name = source` renames, with the new binding on the left like a declaration:

```hll
{ quotient, rem = remainder } := divide(17, 5)
```

The source must have a known struct type and is evaluated exactly once. The compiler validates
all selected fields and same-scope name collisions before introducing any binding. Empty
patterns, duplicate source fields, duplicate resulting names, and nested patterns are rejected.

### 5.5 Buffer-based string interpolation

Interpolation never allocates: the caller supplies a mutable byte buffer and receives the
number of UTF-8 bytes written.

```hll
fmt := import("format")

buf: u8[64] = []
written := fmt.format_into(buf[..], "user={name} code={code}")
match written {
    Ok(n) -> console.print(buf[0..n])
    Err(e) -> handle(e)
}
```

`format.format_into(destination, "...")` is compiler-recognized syntax rather than an ordinary
variadic function: a call of the shape `alias.format_into(expr, string-literal)` is parsed as an
interpolation template whenever the second argument is a string literal, and `alias` must be an
import of the `format` module (any other alias is a compile error). The member name
`format_into` with a string-literal second argument is therefore reserved. The result is
`Result<u64, FormatError>`:

```hll
enum FormatError {
    BufferTooSmall(u64),   ; payload = the complete required byte count
    SizeOverflow
}
```

Semantics:

- The destination must be a writable `u8[]` and evaluates exactly once, first. String literals
  and other known read-only storage are rejected as destinations. Interpolation expressions
  then evaluate exactly once, left to right, before any destination write; aliasing the
  destination from a hole expression is permitted because sizing precedes the first write.
- The operation is transactional. The complete required length is computed first; an
  undersized destination is left byte-for-byte unchanged and reports
  `Err(FormatError.BufferTooSmall(required))`. A required length that exceeds `u64` reports
  `Err(FormatError.SizeOverflow)` before writing (lengths accumulate through a saturating
  all-ones sentinel, which is unreachable for real buffers).
- `{{` and `}}` produce literal braces. An unmatched `{` or `}`, an empty `{}`, a nested `{`,
  and a multi-line hole are compile-time syntax errors at the offending brace. Hole
  expressions are re-lexed from their original source positions, so their diagnostics carry
  real spans.
- Formattable types: signed integers (base-ten `i64` formatting after widening), unsigned
  integers (widened to `u64`), `f32`/`f64`, `bool` (`true`/`false`), `u8[]` byte strings
  (copied verbatim), and struct types satisfying `Format`. Anything else is a compile-time
  error. `u8` values and character literals format as numbers; HLL has no distinct char type.
- Floating-point spelling is deterministic across native and WASM and round-trips the finite
  value: exact decimal digits (base-1e9 bignum over the mantissa) rounded half-even to at
  most 17 significant digits, plain decimal for exponents -4..16, otherwise `d.ddde<exp>`;
  non-finite values spell `nan`, `inf`, and `-inf`, and negative zero spells `-0`. The
  spelling is not guaranteed to be the shortest round-trip form.

Custom types implement the `string` module's `Format` interface with `impl` methods (6.6):

```hll
interface Format {
    formatted_len: (self: Self*) -> Result<u64, FormatError>
    format_exact_into: (self: Self*, destination: u8[]) -> u64
}
```

`formatted_len` must agree with `format_exact_into` and must not mutate observable state; the
formatter receives exactly its declared sub-slice and a length mismatch traps with the stable
bounds diagnostic. An `Err` from `formatted_len` propagates as the whole operation's result
before any write. The `fmt_*` runtime helpers behind the lowering (`fmt_write_i64`,
`fmt_len_f64`, `fmt_subslice`, ...) are ordinary `string` module exports and may be called
directly (11.2).

## 6. Functions, generics, and modules

### 6.1 Functions

```hll
add: (a: i32, b: i32) -> i32 { return a + b }   ; value-returning
log_line: (s: u8[]) { println(s) }              ; void -- omit -> entirely
```

- A value-returning function names its return type after `->`.
- A void function omits the arrow. The `-> ()` form does not exist. A bare `return` ends a
  void function early.
- All parameters are pass-by-value. Aggregates may use a hidden pointer in the ABI without
  changing source semantics.
- Multiple results are returned as an anonymous struct (5.4).

Function pointer values use `(T, U) -> R` for a value-returning callable address and
`(T, U)` for a void callable address. Named parameters are reserved for function declarations.
The legacy `fn(T, U) -> R` type spelling is rejected. A bare function name in value position
coerces to a matching function pointer type, and calling a binding of function pointer type
uses the same `callee(args)` syntax as a direct call. Function pointers are raw code
addresses; they do not carry closure environments.

A function pointer is plain pointer-sized data, so a struct field, array element, or any
other place may hold one. The callee in a call may therefore be an arbitrary expression, not
only a bare name: `record.op(args)`, `table[i](args)`, and `(@handler)(event)` all evaluate
the callee to a function pointer value and then call indirectly. A bare-name call still binds
as a direct call (or enum constructor, cast, or generic instantiation); only a non-name callee
becomes an indirect call. There is no implicit receiver: any state a function field needs is
passed explicitly, usually as another field holding a pointer.

An explicitly typed non-capturing lambda uses `(name: Type, ...) -> Return { ... }` in
expression position. The compiler synthesizes a private function and coerces its address to the
ordinary function-pointer type; no environment object or allocation is created. Omitting `->`
declares a void lambda. Referring to a local outside the lambda parameters is rejected as a
capture. Capturing closures are not part of HLL. The earlier `fn(name: Type)` lambda spelling is
rejected; `fn` is not part of either function-pointer type or lambda syntax.

### 6.2 Methods (`impl` blocks)

Impl members are static sugar over ordinary functions; there is no hidden receiver. An
`impl Type { ... }` block may contain receiver methods and associated functions:

```hll
struct Rect { width: i32, height: i32 }

impl Rect {
    make: (width: i32, height: i32) -> Rect {
        return Rect { .width = width, .height = height }
    }
    area: (self: Rect*) -> i32 { return self.width * self.height }
    width_value: (self: Rect) -> i32 { return self.width }
    scaled: (self: Rect*, k: i32) -> i32 { return self.area() * k }
}

main: () -> i32 {
    r: Rect = Rect.make(6, 7)
    return r.scaled(2) - r.area() - 42   ; 84 - 42 - 42 == 0
}
```

- Each impl member desugars to a free function named `Type_member`. `impl Rect { area: ... }`
  defines `Rect_area`, so methods share the function namespace and must not collide with an
  existing free function of the same mangled name.
- A receiver method's first parameter is named `self` and has type `Type*` or `Type`. A pointer
  receiver operates on the caller's object; a by-value receiver gets a copy, so mutations to
  `self` do not change the caller.
- A member without a leading `self` is an associated function. `Type.function(args)` calls it
  without a receiver; `Rect.make(6, 7)` above is `Rect_make(6, 7)`.
- A call `recv.method(args)` is sugar for `Type_method(self, args)`. The receiver supplies
  `self`: for a `Type*` parameter a value is addressed automatically and a pointer passes through;
  for a `Type` parameter either form loads and passes a copy. A method may call another through
  `self` (`self.area()`).
- If a callable struct field and a statically resolved method share a member name,
  `recv.name(args)` is ambiguous and rejected with both candidates in the diagnostic. Merely
  declaring the collision is allowed; non-call field access is unchanged.
- Dispatch is fully static. For runtime polymorphism, build an explicit vtable struct of
  function pointers (6.1).
- An exported type may expose members with `export impl Type { ... }`. Each member is exported as
  its desugared `Type_member` link symbol; an importing module can call receiver methods normally
  on a value of `alias.Type`. Private impl blocks remain local to their source module.

An impl block may also declare a generic owner pattern and compile-time members:

```hll
impl Matrix<T> {
    const LANES = 4
    type Row = T[4]
    fill: (self: Matrix<T>*, value: T) { ... }
}
```

- `impl Owner<T>` prepends the owner's generic parameters (and bounds) to every function member;
  a member's own generics follow them and must not shadow an owner parameter. Every impl block
  for one owner must declare the same generic parameter list.
- `const NAME = expr` and `type Name = Type` members are projected in source as
  `Owner<args>.Member` (or `Owner.Member` for non-generic owners) and resolve entirely at compile
  time: owner arguments substitute into the member, aliases expand to their concrete type, and
  constants inline their initializer. `Matrix<i32>.Row` is `i32[4]`.
- An associated constant initializer must be a compile-time scalar expression: numeric, boolean,
  and char literals, arithmetic and bitwise operators, primitive casts, sibling constants of the
  same owner, and other associated constants. Strings, calls, and runtime values are rejected, as
  are self-referential definitions.
- Duplicate member names per owner (including a const/type collision) are rejected. Associated
  constants and type aliases cannot be exported and cannot appear in exported signatures; keep
  the impl block private.

#### Constant array lengths

An array length in type position is a compile-time constant expression, not only an integer
literal. Integer literals, arithmetic and bitwise operators, primitive casts, top-level `const`
declarations, and associated constants all qualify.

```hll
const SLOTS = 4
struct Bucket { items: i32[SLOTS] }

fill: <T>() -> i64 {
    lane: i64[Matrix<T>.LANES] = [0, 0, 0]   ; projection folds at specialization
    ...
}
```

- Lengths fold before semantic analysis; a projection whose owner arguments are generic folds
  when the enclosing generic is specialized. The folded value must be non-negative.
- Calls, runtime values, and non-integer results are rejected with the length's own diagnostic.
- A generic aggregate whose field length depends on its own type parameter is the one case the
  early fold cannot close; it is evaluated when the specialization is lowered.

### 6.3 Generics

Type parameters on functions and structs are monomorphized: the compiler emits one concrete
copy per distinct type argument set, name-mangled deterministically, with no boxing and no
runtime type information.

```hll
struct Box<T> { value: T }

max: <T>(a: T, b: T) -> T {
    if a > b { return a }
    return b
}

main: () -> i32 {
    b: Box<i32>* = new(Box<i32>)
    defer free(b)
    b.value = max<i32>(19, 23)
    return b.value - 23
}
```

Type arguments may be explicit (`max<i32>(...)`) or inferred from structurally deducible
literal, local, pointer, array, slice, and named-type arguments; an unconstrained argument
must be given explicitly. Function type parameters may carry an interface bound
(`<T: Measurable>`, see 6.5); an unbounded parameter is unconstrained, and a specialization
that uses an operation the concrete type does not support fails at the specialized site with
an ordinary type error. A recursive specialization that does not converge is diagnosed
rather than allowed to hang.

#### Generics across a module boundary

Generics cross module boundaries. A module interface carries an exported non-generic function
as an `external` signature but an exported generic function as its whole body: the importer
re-parses that template and specializes it into its own object, so no link symbol exists for
the unspecialized generic.

```hll
; mathlib.hll
export scale: (x: i32) -> i32 { return x * 2 }
export max: <T>(a: T, b: T) -> T {
    if a > b { return a }
    return b
}

; user.hll
mathlib := import("mathlib")
main: () -> i32 {
    return mathlib.max<i32>(19, 23) + mathlib.max(1, 2)   ; explicit or inferred
}
```

- A qualified call takes type arguments (`alias.name<T>(args)`) or infers them by the ordinary
  rules. Exported generic aggregates (`alias.Box<i32>`) and interface bounds
  (`<T: alias.Measurable>`) already crossed the boundary and are unchanged.
- Bounds are checked in the importer, at the specialization, against the importer's types.
- Each importer specializes its own copies. Two modules instantiating the same generic at the
  same type get one private copy each; the copies never collide because they are local symbols.
- A generic body may reference its own module's exports and qualified exports from modules the
  provider imports. The required import interfaces propagate transitively to the importer, with
  qualified types and calls intact. Missing modules, dependency cycles, and private members are
  rejected before specialization.

### 6.4 Modules, `import`, and `export`

Each source file is one module. Modules compile separately to their own object and compose
only by object linking; build paths never concatenate HLL source text to form a translation
unit. A module names what it offers with `export` and what it consumes with `import(...)`. The
result is a single source of truth: the module graph and the shared interface both live in
the HLL, not in host wiring tables.

```hll
math := import("./math.hll")           ; bind module `math` (one new top-level name)

export const ZERO = 0                  ; offer a constant to importers
export struct Point { x: i32, y: i32 } ; offer a struct to importers
export add: (a: i32, b: i32) -> i32 { ... } ; offer a function to importers
external puts: (s: u8*) -> i32         ; low-level: a symbol from another unit, resolved at link

main: () -> i32 {
    return math.add(math.ZERO, 2)      ; exports are fields of the module value
}
```

#### `import(...)` is a compile-time module value

`import(path)` is a compiler builtin expression that yields a compile-time module record. It is
valid only in a top-level binding or constant (`alias := import(path)` or
`const alias = import(path)`); it is rejected inside a function body. The record has no runtime
storage, no address, and no IR value: it exists only so its exported declarations can be named
as fields (`math.add`, `math.Point`, `math.ZERO`). An import binding introduces exactly one new
top-level name; the target's exports do not enter the importer's bare namespace.

#### Visibility

`export` marks a declaration a field of the module value; an unexported declaration is module
private and is not a field. Exportable forms are `type`, `const`, binding (global), `struct`,
`enum`, and function declarations. Naming a missing or private member (`math.private_helper`)
is a compile error at the member segment: a declared-but-unexported member is reported as
private (suggesting `export`), while an undeclared member is reported as a missing export.

#### Qualified access

Exports are reached through the alias: `math.add(a, b)` calls exported `add`, `math.ZERO` reads
exported const `ZERO`, `math.Point` names exported struct `Point` in type position. An exported
function or global lowers to the same link reference an `external` would; an exported `type` or
`const` folds in the importer with no link symbol. Qualified calls are direct calls, not
indirect function-pointer calls.

For modules that preserve legacy flat link symbols, the host pipeline also accepts a short member
spelling when it can map it unambiguously to an exported symbol: `pmm.alloc()` resolves to
`pmm_alloc`, `scheduler.init()` resolves to `scheduler_init`, and `klog.ok()` resolves to
`klog_ok`. This is a source-level namespace convenience only; it does not rename object symbols
or change `.globl` visibility.

Unsigiled names inside `asm { }` remain literal assembler/linker names (`call trap_handler`,
`la t0, pmm_free_head`) and do not use qualified HLL access. In a typed bridge operand, however,
`$alias.exported_global` uses normal module visibility and resolves to the imported global's link
symbol; later segments form a static field chain. A module that refers to an imported symbol only
through an unsigiled raw instruction still imports it so the build closure includes the provider.
Such raw references require the link spelling expected by the selected mangling mode.

#### Paths

| Form | Meaning |
| --- | --- |
| `import("./math.hll")` | Local file relative to the importing module. |
| `import("../util/math.hll")` | Local file via a normalized relative path. |
| `import("http")` | Standard library or package module named `http`. |

Bare package names must not resolve to local project files. Imports are pure: resolving one
parses and type-checks the target's exported interface and adds a link edge, but does not run
the target's top-level code. Effectful setup lives behind an explicit function (`db.init()`).
Cyclic imports are rejected with a diagnostic that names the cycle.

The earlier whole-module form `import "name"` is no longer accepted. Imports must bind a
module value (`alias := import(path)` or `const alias = import(path)`) and exported members
must be reached through that alias.

#### `external` (low level)

`external name: (params) -> ret` and `external name: type` declare a symbol defined in another
unit with no body, resolved at link. `external` pulls in no module and contributes no link
edge; it only names a symbol the linker is expected to satisfy from some object already in the
link set. It remains the primitive that `import` is built on: an imported function lowers to
the same reference an `external` would. Hand-written `external` stays valid for cases the
registry does not cover, but ordinary cross-module sharing should use `import`/`export`.

#### Implementation status

The mechanisms above are the target. Current status:

- `external` is fully implemented and remains the low-level link primitive. Ordinary bundled
  kernel APIs have migrated to `import`/`export`; hand-written `external` remains for boundary
  symbols such as runtime entry points and trap assembly edges.
- `export` is retained on the AST (`Declaration::exported`) and carried into IR for functions
  and globals. The RV64 backend emits `.globl` only for exported declarations; private
  declarations remain local object symbols. The closure build still mangles every module's own
  fn/global symbols to `module__name` (private and exported alike) so unexported names do not
  collide across modules.
- `import` interface resolution is implemented for the host pipeline. `CompilationPipeline`
  carries a module resolver (name -> source) and, for each direct `import`, prepends the
  target's extracted interface (`hll_to_ir::imports`): exported `type`/`const`/`struct`/`enum`
  verbatim, exported generic functions with their bodies, and other exported `fn`/globals as
  `external`. Imports required by that interface propagate recursively and resolve in the scope
  of the module that declared them; implementation-only imports do not propagate. The in-VM `cc`
  toolchain and the raw `HllCompiler` path do not resolve imports; the import decl is inert there.
- During interface resolution the host parses the importer once and each dependency once
  per visit. Queries borrow a `ParsedModule` until final interface rendering consumes it
  to rewrite qualified names. No parsed state is retained across builds.
  `hll_to_ir::imports::import_parse_count()` counts import-query parse attempts on the
  current thread, including failures. The main compiler reports parser and IR lowering
  attempts separately via `HllCompiler::stage_counts()`. The host's `PipelineMetrics::measure`
  includes nested synchronous builds on that thread and sums successful object and linked
  section bytes before serialization. Timing covers the whole measured operation.
- Qualified `alias := import(path)` is implemented for value, call, const, and type exports:
  the pipeline resolves each module binding, prepends its interface, and passes the alias's
  exported names to the compiler, which rewrites `alias.member`, `alias.member(args)`, and
  `alias.Type` to the flat export reference and reports unknown or private members against the
  named module. Short member aliases are generated from exported names by stripping the import
  alias prefix (`pmm_alloc` -> `alloc`) or a kernel `k` prefix (`kshutdown` -> `shutdown`) when
  the mapping is unique. In a mangling closure build, each module's link-symbol exports resolve
  to `module__name` (const/type exports still fold flat); imports of stdlib (precompiled-flat)
  modules resolve flat. When mangling is off the flat namespace applies and duplicate imported
  export names or collisions with local top-level declarations are rejected. Bare names resolve
  through the target stdlib and host registry; paths beginning with `./`, `../`, `.\\`, `..\\`,
  or an absolute path resolve from the importing source file's directory, not the registry.
- The host pipeline compiles the transitive closure of qualified `import(path)` dependencies
  into per-module objects, dependencies first. Per-module mangling is on by default (so two
  modules may export the same name). Cycles are rejected under mangling and for kernel builds, including flat kernel builds.
  Flat non-kernel builds tolerate cycles.
  Kernel mode preserves the flat ABI names `kmain`, `_s_trap_host`, and `trap_handler` in
  both definitions and imported interfaces. These names are ordinary module symbols in other
  targets; `_start` and `main` remain flat entry symbols in every target.
  The kernel uses mangling after isolating its inline-assembly labels and removing its production
  import cycle. Header-only modules (for example `kernel_abi`) are skipped and reach importers via the
  prepended interface.
- The bundled resolver covers kernel modules through canonical crate-relative IDs such as
  `kernel/core/kernel_abi.hll` and `kernel/syscall/syscalls.hll`, and stdlib modules
  (`alloc`, `vec`, `owned_string`, `arena`, `pool`, `string`, `format`, `mem`, `ascii`,
  `console`, `sys`, `cstr`, `runtime`, `klog`) through the generated registry. Stdlib sources use
  canonical crate-relative registry IDs, while `stdlib.build` maps those IDs to target-facing
  logical module names. It composes `common` with `baremetal` or `hosted_platform` and a target
  overlay. Kernel TUs import the providers they use with qualified
  aliases; `kernel_abi.hll` exports the PCB/trap-frame structs and ABI constants. The
  production kernel build (`ensure_kernel_binary`, the GUI, the CLI, and the integration tests)
  drives the link set from the `my_kernel` closure with mangling on, linking it against the
  precompiled stdlib objects plus the boot `entry`. The kernel-mode source prelude
  (auto-prepended `kernel_abi.hll`) remains as the fallback for the raw `HllCompiler` path, where
  the import is inert. The split `as`/`cc`/`ld`/`shell` tools are also closure-built through
  qualified relative imports; `as` and `cc` keep their layout headers as shared record prelude.
  User programs use qualified stdlib imports rather than hand-written `external` declarations;
  `external` remains reserved for ABI/runtime edges such as `_start` calling user `main`.

Migration order: (1) interface import for `type`/`const`/signatures, retiring the source
prelude where possible; `as`/`cc` still need layout prelude for shared records); (2)
`import`-driven transitive link closure with per-module mangling, now driving the kernel and
userspace tool builds (`aux_sources` retired for bundled manifests); (3) `export` visibility
enforcement at the object level (`.globl` only for exports), now implemented for host HLL builds.
`external` remains for ABI/syscall declarations and explicit cross-object symbols.

### 6.5 Interfaces and generic bounds

An `interface` declares required method signatures. A bound on a generic function, struct,
enum, or type-alias parameter (`<T: Measurable>`) requires the concrete type substituted for
`T` to provide those methods. Everything is resolved at compile time: dispatch stays static,
and no vtable or fat pointer is generated.

```hll
interface Measurable {
    area: (self: Self*) -> i32
}

struct Rect { width: i32, height: i32 }

impl Rect {
    area: (self: Rect*) -> i32 { return self.width * self.height }
}

double_area: <T: Measurable>(v: T*) -> i32 {
    return v.area() + v.area()
}

main: () -> i32 {
    r: Rect = Rect { .width = 6, .height = 7 }
    return double_area<Rect>(&r) - 84   ; 0
}
```

- An interface body lists method signatures only (no bodies). `Self` is a placeholder for
  the implementing type; each method's first parameter must be `self: Self*`.
- Bounds are written `param: Interface` inside any generic declaration's type-parameter list.
  Multiple bounds on one parameter use `+`, as in `<T: Readable + Writable>`, and all must be
  satisfied. Duplicate parameters and duplicate bounds are rejected.
- A type `X` satisfies a bound when, for every interface method `m`, a concrete function
  `X_m` exists whose signature equals the interface signature with `Self` = `X`. Desugared
  `impl` methods (6.2) and hand-written free functions both qualify.
- Named struct types, including concrete generic instantiations, can satisfy a bound; primitives
  are rejected. For `Box<i32>`, the implementation function keeps the base convention
  `Box_method`, but its `Self` positions must be exactly `Box<i32>`. Bounds are checked when the
  generic is specialized or the generic aggregate/alias is instantiated. Nested type arguments
  are checked inside-out. An unknown interface is an error even if the declaration is never used.
- Interfaces are compile-time contracts with no link symbol. `export interface Name` exposes the
  header to importers, and qualified bounds use the module path (`<T: geometry.Measurable>`).
  Extracted interface names are module-prefixed internally, so equal short names from different
  modules remain distinct. An exported declaration cannot expose a private interface in a bound.
- Runtime polymorphism is opt-in through `dyn Interface` (6.6) or an explicit manual vtable
  struct (6.1).

### 6.6 Dynamic interface values

`dyn Interface` is an explicitly constructed, copyable non-owning wide pointer. It stores an
erased `u8*` object pointer and one function pointer for each interface method. Converting a
concrete pointer uses the postfix cast `ptr as dyn Interface`; no implicit conversion or
allocation occurs.

```hll
interface Measurable {
    area: (self: Self*) -> i32
}

r: Rect = Rect { .width = 6, .height = 7 }
m: dyn Measurable = (&r) as dyn Measurable
result: i32 = m.area()                 ; indirect call, result is 42
```

- The cast operand must be a pointer to a plain named struct that satisfies the interface by the
  same `Type_method` signature rule as a generic bound (6.5).
- A dynamic method call passes the stored object pointer to the stored function pointer. Other
  arguments and the return value retain their declared interface types.
- `Self` is supported only in the required `self: Self*` receiver. A method mentioning `Self` in
  another parameter or its return type makes that interface ineligible for `dyn` use.
- Dynamic values may be copied, assigned, stored in aggregates, passed by pointer, and returned by
  value. The referenced object must remain alive; the dynamic value does not own or free it.
- `dyn Interface` is the wide-pointer value itself. An ordinary suffix pointer, as in
  `dyn Measurable*`, points to a slot holding that value. Arrays use the unsurprising
  `dyn Measurable[N]` spelling. Dynamic values have no implicit null value; equality is not
  defined.
- Generic concrete types and cross-module interfaces are not supported for dynamic conversion.

## 7. Control flow, enums, and resource management

### 7.1 Control flow

`if` / `else`, `while`, `break`, `continue`, and `for` are supported.

```hll
sum := 0
for n in 0..10 { sum += n }     ; range; ..= is inclusive
for v in view { sum += v }      ; iterate an array or slice
for v in bag { sum += v }       ; iterate a user type through its contract
```

`for var in iterable { ... }` iterates a range, a fixed array, a slice, or a value whose type
provides the iterable contract, and desugars to a `while` loop. The end of a range is
evaluated once; `continue` still advances the loop.

The operand may be any expression. A named array or value is iterated in place, so the loop sees
writes made to later elements. Any other operand, such as a struct field or call result, is
evaluated once into a hidden local. An array or struct field is therefore copied before the loop:
writes to the field do not affect the iteration, and an `at` that modifies `self` modifies the
copy. A slice copies only its pointer and length, so its elements are still read in place.

#### The iterable contract

A named struct is iterable when it provides both members below, by `impl` (6.2) or as
hand-written free functions. Nothing else is required and no `interface` declaration is
involved: the element type is whatever `at` returns, which an interface signature could not
name without interface-associated types.

```hll
impl Bag {
    len: (self: Bag*) -> i64 { return self.count }
    at:  (self: Bag*, index: i64) -> i32 { return self.items[index] }
}
```

- `for v in bag` becomes an index loop: `len` is called once before the loop, `at` once per
  iteration, and `v` binds the returned element by value. Both are direct calls, resolved
  statically like any other method; no vtable, allocation, or iterator object exists.
- The contract is checked where the loop is compiled. Inside a generic, that is the
  specialization: `for v in container` over `container: T*` fails at the specialized site if
  the concrete `T` provides neither member, exactly like any other unbounded generic operation.
- An imported type satisfies the contract through its exported `impl` (6.4).
- A type providing neither member, or only one of them, is not iterable and the loop is
  rejected naming the contract.

### 7.2 Enums, `match`, and `?`

An enum is a tagged union with unit and payload variants. Its runtime layout is
`{ tag: i64, payload }`, where the payload area is sized to the largest variant.

```hll
enum Shape { Circle(f64), Rect(f64, f64), Empty }

area: (s: Shape) -> f64 {
    match s {
        Circle(r)  -> { return 3.14159 * r * r }
        Rect(w, h) -> { return w * h }
        Empty      -> { return 0.0 }
    }
}
```

A unit variant is constructed by naming it; a payload variant by calling it (`Circle(2.0)`).
Either form may be qualified by its enum (`Shape.Circle(2.0)`, `Shape.Empty`), including the
prelude enums (`Option.Some(1)`). Two enums in scope may declare the same variant name; a bare
use that several of them could mean is an error naming the candidates, and qualification
resolves it. Arm patterns may qualify the same way (`Shape.Circle(r)`); a bare arm pattern
resolves against the scrutinee's enum, so arms never need a qualifier.

`match` is exhaustive: every variant must be covered, or a catch-all (`_` or a lowercase
binding) provided. A `match` may produce a value when every arm is a `-> expr` value arm whose
types agree; it is usable as a binding initializer, assignment right-hand side, or return
value.

A `match` on an integer scrutinee instead dispatches on scalar value equality. Arms are
integer or char literals (`'A'` reads as its ascii byte; a leading `-` forms a negative
literal) or a bare name that resolves to an integer constant, plus a binding or `_` catch-all
that sees the scrutinee value. Such a match cannot enumerate its domain, so a catch-all is
required. A const pattern must be the constant's capitalized form (it parses as a bare unit
name); a lowercase name is always read as a binding catch-all.

```hll
classify: (c: i32) -> i32 {
    return match c {
        '\n' -> 10
        '\t' -> 9
        _    -> c
    }
}
```

A leading `-N` literal pattern is only unambiguous in block-body arms or as the first arm,
since bare `-> expr` value arms parse newline-insensitively (a value arm followed by `-N`
reads as subtraction).

The prelude provides `Option<T>` (`Some(T)` / `None`) and `Result<T, E>` (`Ok(T)` /
`Err(E)`) unless a user declaration shadows the name. Postfix `?` propagates failure with a
visible early return:

```hll
run: (in: u8[]) -> Result<i32, ParseError> {
    n := parse(in)?            ; Ok(v) yields v; Err(e) returns Err(e) from run
    return Ok(n * 2)
}
```

`?` accepts only `Option<T>` and `Result<T, E>`, requires the enclosing return type to carry
the propagated failure, and for `Result` requires compatible error payloads.

### 7.3 The `defer` statement

A deferred call runs when the enclosing function exits, in LIFO order. Arguments are captured
at declaration time, not at execution, so reassigning a captured variable afterward does not
affect the deferred call. A `defer` statement may not contain a `return`.

```hll
ptr: i32* = new(i32)
defer free(ptr)          ; captures this ptr value now
ptr = new(i32)           ; the deferred free still targets the first allocation
```

### 7.4 Bounds and trap behavior

A failed slice/array bounds check, and any other checked runtime failure, transfers to a
non-returning trap with a stable diagnostic code. In the VM and kernel this is observable as a
clean halt carrying that code; raw-pointer access is documented as unchecked.

| Check | Code |
|-------|------|
| Slice or array bounds | 134 |
| `assert(cond)` | 101 |

`assert(cond)` takes one `bool` and traps through that path when it is false; it produces no
value and emits no call. There is no message argument: the diagnostic code is the whole
report. A unit that declares its own `assert` function keeps that meaning instead.

```hll
consume: (buf: u8[], count: u64) {
    assert(count <= buf.len)
}
```

## 8. Inline assembly

`asm { }` combines raw RISC-V instructions with typed bridge operations. It exists for low-level
system code such as entry points, trap handlers, and syscall wrappers; application code should
not normally need it.

```hll
write: (fd: i64, buf: u8[]) -> i64 {
    result: i64 = 0
    asm {
        mv a0, $fd
        mv a1, $buf.ptr
        mv a2, $buf.len
        li a7, 64
        ecall
        mv $result, a0
    }
    return result
}
```

- `mv reg, $place` loads an HLL value into an integer register.
- `mv $place, reg` stores an integer register into mutable HLL storage.
- `la reg, $place` loads the address of HLL storage.
- `$place` follows normal scope and visibility. It may name a parameter, local, same-module global,
  imported exported global, or a static struct/slice field chain. It cannot contain a dereference,
  call, arithmetic expression, or dynamic index.
- `mv` accepts `bool`, integer, pointer, and function-pointer storage of at most eight bytes. Use
  `la` for aggregates. Destination registers cannot be `zero`/`x0` or `sp`; floating-point
  registers are not bridge operands.
- Each bridge runs exactly where authored. Compiler-generated address temporaries are saved in
  frame scratch slots and restored before the next raw instruction, so unrelated hardware
  registers are unchanged.
- All other lines remain raw assembly. Unsigiled names are literal linker symbols. Data directives,
  nested blocks, and branches or labels that cross an asm block boundary are not allowed.

## 9. Formal grammar (EBNF)

### 9.1 Lexical grammar

```ebnf
ident       = letter { letter | digit | "_" };
integer     = digit { digit | "_" };
hex_integer = "0x" hex_digit { hex_digit | "_" };
bin_integer = "0b" bin_digit { bin_digit | "_" };
float       = digit { digit } "." digit { digit } [ exponent ];
char        = "'" ( any_char - "'" | escape ) "'";
string      = '"' { any_char - '"' } '"';
comment     = ";" { any_char - newline };
newline     = "\n" | "\r\n";
```

### 9.2 Syntactic grammar

```ebnf
program        = { declaration };
declaration    = binding_decl | function_decl | struct_decl | enum_decl | type_decl
               | const_decl | import_decl | export_decl | external_decl
               | impl_decl | interface_decl;
impl_decl      = "impl" identifier "{" { function_decl } "}";
interface_decl = "interface" identifier "{" { method_sig } "}";
method_sig     = identifier ":" "(" param_list ")" [ "->" type ];
import_decl    = module_import | "import" string;
module_import  = identifier ":=" "import" "(" string ")"
               | "const" identifier "=" "import" "(" string ")";
export_decl    = "export" declaration;
external_decl  = "external" identifier ":" [ type_params ] "(" [ param_list ] ")"
                 [ "->" type ];
binding_decl   = identifier ":" type "=" expression
               | identifier ":=" expression;
struct_decl    = "struct" identifier [ type_params ] "{" [ field_decl { separator field_decl }
                 [ "," ] ] "}";
enum_decl      = "enum" identifier [ type_params ] "{" variant { separator variant }
                 [ "," ] "}";
separator      = "," | newline;
variant        = identifier [ "(" type { "," type } ")" ];
type_decl      = "type" identifier [ type_params ] "=" type;
const_decl     = "const" identifier "=" expression;
field_decl     = identifier ":" type;
type_params    = "<" type_param { "," type_param } ">";
type_param     = identifier [ ":" qualified_name { "+" qualified_name } ];
qualified_name = identifier { "." identifier };
type           = primitive_type | identifier [ type_args ] | dyn_type | struct_def
               | function_pointer_type | array_type | slice_type | pointer_type;
dyn_type       = "dyn" identifier;
type_args      = "<" type { "," type } ">";
struct_def     = "{" [ field_decl { separator field_decl } [ "," ] ] "}";
function_pointer_type = "fn" "(" [ type { "," type } ] ")" [ "->" type ];
array_type     = type "[" integer "]";
slice_type     = type "[" "]";
pointer_type   = type "*";
primitive_type = "i8" | "i16" | "i32" | "i64" | "u8" | "u16" | "u32" | "u64"
               | "f32" | "f64" | "bool";
function_decl  = identifier ":" [ type_params ] "(" [ param_list ] ")" [ "->" type ] block;
param_list     = parameter { "," parameter };
parameter      = identifier ":" type;
block          = "{" { statement } "}";
statement      = expression | binding_decl | assignment | destructure_assign | destructure_bind
               | if_stmt | while_stmt | for_stmt | return_stmt | defer_stmt | asm_block;
assignment     = place ( "=" | compound_op ) expression;
destructure_assign = "{" field_decl { "," field_decl } [ "," ] "}" "=" expression;
destructure_bind   = "{" bind_field { "," bind_field } [ "," ] "}" ":=" expression;
bind_field     = identifier [ "=" identifier ];  (* binding [= source field] *)
compound_op    = "+=" | "-=" | "*=" | "/=" | "%=" | "&=" | "|=" | "^=" | "<<=" | ">>=";
if_stmt        = "if" expression block [ "else" ( if_stmt | block ) ];
while_stmt     = "while" expression block;
for_stmt       = "for" identifier "in" ( range_expr | expression ) block;
range_expr     = [ expression ] ( ".." | "..=" ) [ expression ];
return_stmt    = "return" [ expression ];
defer_stmt     = "defer" expression;
asm_block      = "asm" "{" { asm_operation } "}";
asm_operation  = asm_bridge | asm_line;
asm_bridge     = "mv" integer_reg "," asm_place
               | "mv" asm_place "," integer_reg
               | "la" integer_reg "," asm_place;
asm_place      = "$" identifier { "." identifier };
integer_reg    = identifier;
expression     = match_expr | binary_expr | cast_expr | unary_expr | postfix_expr
               | format_into;
format_into    = identifier "." "format_into" "(" expression "," string ")";
               (* string = interpolation template; see 5.5 *)
match_expr     = "match" expression "{" arm { arm } "}";
arm            = pattern "->" ( block | expression );
pattern        = "_" | variant_name [ "(" pattern { "," pattern } ")" ]
               | [ "-" ] ( integer | char );
variant_name   = [ identifier "." ] identifier;  (* enum-qualified or bare *)
cast_expr      = expression "as" type;
unary_expr     = ( "@" | "&" | "-" | "!" | "~" ) expression;
postfix_expr   = primary_expr { "." identifier | "[" index_or_range "]"
                 | "(" [ arg_list ] ")" | "?" };
index_or_range = expression | range_expr;
primary_expr   = identifier [ type_args ] | literal | "(" expression ")"
               | array_literal | struct_literal | new_expr;
new_expr       = "new" "(" type [ "," expression ] ")";
array_literal  = "[" [ expression { "," expression } ] "]";
struct_literal = [ identifier ] "{" [ literal_body ] "}";
literal_body   = field_init { separator field_init }
                 [ separator ".." | "," ] | "..";
field_init     = "." identifier "=" expression;
```

### 9.3 Operator precedence

| Level | Operators | Associativity |
|-------|-----------|---------------|
| 1 | `() [] . ? as` (postfix) | Left |
| 2 | `@ & - ! ~` (unary) | Right |
| 3 | `* / %` | Left |
| 4 | `+ -` | Left |
| 5 | `<< >>` | Left |
| 6 | `&` (bitwise) | Left |
| 7 | `^` (bitwise) | Left |
| 8 | `\|` (bitwise) | Left |
| 9 | `< <= > >=` | Left |
| 10 | `== !=` | Left |
| 11 | `&&` (logical, also spelled `and`) | Left |
| 12 | `\|\|` (logical, also spelled `or`) | Left |
| 13 | `=` and compound assignment | Right |

The bitwise operators bind tighter than the comparisons, unlike C: `flags & MASK == 0` is
`(flags & MASK) == 0`, the reading mask tests need.

`as` is a high-precedence postfix operator and applies to the single operand on its left.
`a + b as u32` is `a + (b as u32)`, `ptr + 3 as u8*` is `ptr + (3 as u8*)`, and
`@ptr as i32` is `@(ptr as i32)` (cast then dereference), not `(@ptr) as i32`.
Parenthesize the operand to cast a larger expression or a dereference: write
`(a + b) as u32` and `(@ptr) as i32`.

Evaluation order: binary operands, function arguments, and struct-literal fields are evaluated
strictly left to right, each base/index/call expression exactly once. `defer` cleanup runs in
LIFO order at scope exit.

### 9.4 Compound assignment

`lhs OP= rhs` is shorthand for `lhs = lhs OP rhs`, available for `+= -= *= /= %=` and the
bitwise/shift forms `&= |= ^= <<= >>=`. The right-hand side is the whole expression, so
`x -= a + b` means `x = x - (a + b)`.

## 10. Memory safety framework

- Pointer type `T*` is the set of addresses holding values of type `T`. There are no implicit
  conversions; the type system separates `T` and `T*`, and casting requires explicit `as`.
- `&` marks a place as escaping; returning a pointer to a local is a compile error.
- Slice and array indexing are bounds-checked (5.3, 7.4); raw-pointer indexing is the explicit
  unchecked escape hatch.
- Every heap allocation needs a matching `free()`/`defer free()`. Memory safety is a
  single-threaded guarantee; concurrency requires external synchronization.

## 11. Standard library reference

### 11.1 Standard library modules

```hll
console := import("console")
sys     := import("sys")       ; hosted targets only
cstr    := import("cstr")      ; hosted targets
string  := import("string")
fmt     := import("format")
mem     := import("mem")
alloc   := import("alloc")
vec     := import("vec")
```

The normal source API is qualified through imports:

```hll
console.writeln("hello".ptr)
fd: i64 = sys.open("/tmp/a", 0)
view: u8[] = cstr.view("a".ptr, 2)
ok: bool = string.equals("x", "x")
mem.copy(dst, src, n)
ptr: u8* = alloc.malloc(64)
values: vec.Vec<i32> = { .ptr = null, .len = 0, .capacity = 0 }
```

`console.print`/`console.println` take a `u8[]` slice (string literals are slices) and write
the exact byte range with no NUL scan. `console.putchar`, `console.write`,
`console.writeln`, `console.print_int`, and `console.print_hex` keep unique prefixed link
symbols internally but are reached through the short qualified member names above. Hosted
targets provide `sys.*` syscall wrappers; freestanding and kernel targets omit that module.

### 11.2 Strings

A string value is a `u8[]` slice (3.4): `.ptr`, `.len`, bounds-checked indexing, `for`, and
range slicing all apply. The `string` module provides length, equality, copy, concatenation,
and search helpers over slices.

The `format` module carries the interpolation runtime (5.5): `FormatError`, the `Format`
interface, and the `fmt_*` length/write helpers (`fmt_len_i64`, `fmt_write_u64`,
`fmt_write_f64`, `fmt_write_bytes`, `fmt_subslice`, ...). They are plain exports and can be
used directly for manual formatting without `format_into`.

### 11.3 Option and Result

`Option<T>` and `Result<T, E>` (7.2) are the standard carriers for absence and failure. Prefer
them with `match` and `?` over ad-hoc `{ value, error }` records or `null` sentinels.

### 11.4 Allocator ABI

The `alloc` module exports an aligned, fallible allocation ABI shared by every target. The raw
byte source behind it is target-specific (`stdlib/platform/*/heap.hll`):
hosted userspace grows the program break via `brk`; freestanding and kernel builds bump a
64 KiB bootstrap buffer plus an optional larger region a kernel registers at boot with
`heap_set_region(start, end)`.

```hll
enum AllocError { OutOfMemory, InvalidAlignment, SizeOverflow }

allocate:   (size: u64, align: u64) -> Result<u8*, AllocError>
reallocate: (ptr: u8*, old_size: u64, new_size: u64, align: u64) -> Result<u8*, AllocError>
deallocate: (ptr: u8*, size: u64, align: u64)
```

- Alignment must be a nonzero power of two; anything else returns `InvalidAlignment` before
  the allocator runs. Checked size arithmetic returns `SizeOverflow` the same way.
- `allocate(0, align)` succeeds with an aligned, non-null dangling pointer that reserves no
  storage and must never be dereferenced; deallocating a zero-sized allocation is a no-op.
- `reallocate` preserves the first `min(old_size, new_size)` bytes. On failure the old
  allocation and pointer stay valid and unchanged. Reallocating to zero releases the old
  allocation and returns the dangling pointer.
- Failure is reported only through `Result`; success never returns null.
- `malloc(size) -> u8*` and `free(ptr)` remain as compatibility wrappers (8-byte alignment,
  null on failure).
- `checked_mul`, `checked_add`, and `array_bytes(count, element_size)` are the shared
  checked layout helpers; `array_bytes` treats zero-sized elements as occupying no storage.

There is no allocator interface or per-container allocator parameter; hosted-versus-kernel
selection happens when the standard library is linked.

### 11.5 Containers

`Vec<T>`, `OwnedString`, `Arena`, and `Pool<T>` live in the `vec`, `owned_string`, `arena`, and
`pool` modules. They build on `alloc` through ordinary qualified imports. They follow the
raw-pointer model: copying a container copies its
fields and aliases the same allocation; the programmer deinitializes it exactly once and
must not use stale aliases. All operations are failure-atomic: container state changes only
after a successful allocation. Growth policy (e.g. capacity doubling) is non-contractual.

- `Vec<T> { ptr, len, capacity }` counts elements, not bytes: `init`, `reserve`, `push`,
  `pop(out)`, `get(index) -> T*` (null when out of range), `clear`, `deinit`. For zero-sized
  `T`, `push` grows `len` without allocating and element storage is never dereferenced.
- `OwnedString` wraps a `Vec<u8>` and keeps valid UTF-8 after every public operation:
  `init`, `from_slice`, `append`, `as_slice -> u8[]`, `length`, `clear`, `deinit`. Invalid
  bytes are rejected with `StringError.InvalidUtf8`; allocation failures pass through as
  `StringError.Alloc(AllocError)`. `utf8_valid(data, len)` is the exported validator.
- `Arena` bump-allocates from chunks (`alloc(size, align)`); individual frees are
  impossible. `reset` keeps the chunks for reuse and invalidates every returned pointer;
  `deinit` releases everything.
- `Pool<T>` hands out fixed-layout slots that never move: `alloc() -> Result<T*, _>`,
  `release(ptr) -> bool`, `deinit`. `release` returns false for a pointer from another
  pool, a misaligned or interior pointer, and a double release.

## 12. Roadmap (non-normative)

The following are reserved or planned for a later language revision (V2.1). The compiler does
not accept incomplete forms of them today; they are documented here only so the normative
sections above are not mistaken for the full long-term design.

- **Classes.** First-class `class` declarations remain future work. `struct` remains the
  plain-data type; `type` remains alias-only; opt-in runtime dispatch is provided by
  `dyn Interface` (6.6).
- **Bounds beyond functions.** Interface bounds on `struct`/`enum`/`type` parameters.
- **Richer runtime.** Escape-analysis stack promotion, SIMD lane generation, and
  debug-symbol generation. (The allocator ABI and arena/pool containers shipped; see 11.4
  and 11.5.)

## Appendix A: HLL-0 (the self-hosting subset)

HLL-0 is the deliberately tiny subset the in-VM compiler `cc` accepts. It is not a separate
language: every HLL-0 program is also a valid HLL program except for the one I/O intrinsic
below. HLL-0 drops everything that needs a type checker or heap: one numeric type, no
pointers, structs, arrays, floats, casts, slices, `defer`, or inline `asm`.

### A.1 Types

Only `i32`. Every local, parameter, and return value is `i32`; arithmetic wraps modulo 2^32
(two's complement). There is no `bool`: comparisons yield `i32` `0`/`1`, and `if`/`while`
conditions test "non-zero".

### A.2 Program shape

A program is a list of function definitions. Execution starts at `main: () -> i32`; the `i32`
it returns becomes the process exit code. Functions take zero or more `i32` parameters and
return `i32`.

```hll
name: (p0: i32, p1: i32) -> i32 {
    ; statements
}
```

### A.3 Statements

| Statement | Form |
|-----------|------|
| Local declaration | `name: i32 = expr` |
| Assignment | `name = expr` |
| Conditional | `if expr { ... }` (no `else` in HLL-0) |
| Loop | `while expr { ... }` |
| Return | `return expr` |
| Expression statement | a bare call, e.g. `putc(10)` |

`break`/`continue`/`defer` are out of HLL-0 scope.

### A.4 Expressions

Integer and `'c'` char literals, parameter/local identifiers, function calls `f(a, b)`, the
binary operators `+ - * / %`, and the comparisons `< <= > >= == !=` (which produce `0`/`1`).
A char literal is its ascii byte, so `putc('A')` equals `putc(65)`. Multiplicative binds above
additive above comparison; parenthesize anything ambiguous.

### A.5 I/O intrinsic

`putc(ch: i32)` writes the low byte of `ch` to file descriptor 1. It is the only intrinsic;
`cc` lowers a `putc` call to a plain `call putc`, left undefined and resolved at link time
against the asm stdlib (`programs/user/sample/stdlib/stdlib.s`). Process exit is `main`'s
return value, lowered to an exit ecall. All other output is built from `putc`.

### A.6 Codegen target

`cc` emits naive stack-machine RISC-V in the subset the in-VM assembler `/bin/as` covers:
every local occupies a stack slot, operands are reloaded before each use, arguments pass in
`a0..a7`, and each function keeps `ra` in its frame across calls. The pure-HLL-0 sample
`programs/user/sample/hello/hello.hll` omits any `putc` definition; the in-VM
`cc` -> `as` -> `ld` -> run
toolchain assembles and links it against the asm stdlib.
