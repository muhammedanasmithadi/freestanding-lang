// Memory model demo. Each mode shows one ownership strategy and prints
// what happened. Build with:
//   gcc -fsanitize=address,undefined -g -O0 memdemo.c -o memdemo
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

#define LOG(...) printf(__VA_ARGS__)

// ---------- 1. stack vs heap ----------
static void stack_vs_heap(void) {
    LOG("\n=== stack vs heap ===\n");
    int on_stack = 42;
    int *on_heap = malloc(sizeof(int));
    *on_heap = 42;

    LOG("stack address  %p\n", (void *)&on_stack);
    LOG("heap address   %p\n", (void *)on_heap);
    LOG("stack grows down, heap grows up: the two regions move toward each other\n");
    free(on_heap);
}

// ---------- 2. arena ----------
typedef struct {
    char *base;
    size_t cap;
    size_t used;
} Arena;

static Arena arena_new(size_t cap) {
    Arena a = { malloc(cap), cap, 0 };
    return a;
}

static void *arena_alloc(Arena *a, size_t n) {
    size_t aligned = (n + 15) & ~(size_t)15;
    if (a->used + aligned > a->cap) return NULL;
    void *p = a->base + a->used;
    a->used += aligned;
    return p;
}

static void arena_reset(Arena *a) {
    LOG("  arena_reset: releasing %zu bytes in one step\n", a->used);
    a->used = 0;
}

static void arena_demo(void) {
    LOG("\n=== arena ===\n");
    Arena a = arena_new(4096);
    LOG("arena base      %p\n", (void *)a.base);

    char *x = arena_alloc(&a, 100);
    char *y = arena_alloc(&a, 100);
    char *z = arena_alloc(&a, 100);
    LOG("block x         %p\n", (void *)x);
    LOG("block y         %p  (+%ld bytes, contiguous)\n", (void *)y, y - x);
    LOG("block z         %p  (+%ld bytes, contiguous)\n", (void *)z, z - y);
    LOG("used so far     %zu bytes\n", a.used);

    arena_reset(&a);
    char *x2 = arena_alloc(&a, 100);
    LOG("after reset, new block %p  (same address as old x: %s)\n",
        (void *)x2, x2 == x ? "yes" : "no");
    LOG("free(x) does not exist here. Lifetime ends when the arena ends.\n");
    free(a.base);
}

// ---------- 3. reference counting ----------
typedef struct Node {
    int value;
    int refs;
    struct Node *next;
} Node;

static Node *node_new(int value) {
    Node *n = malloc(sizeof(Node));
    n->value = value;
    n->refs = 1;
    n->next = NULL;
    LOG("  alloc node value=%d refs=1\n", value);
    return n;
}

static void node_retain(Node *n) { n->refs++; }

static void node_release(Node *n) {
    n->refs--;
    LOG("  release node value=%d refs=%d\n", n->value, n->refs);
    if (n->refs == 0) {
        LOG("  free node value=%d  (last reference gone)\n", n->value);
        if (n->next) {
            LOG("  a's outgoing edge to node value=%d is dropped too\n", n->next->value);
            node_release(n->next);
        }
        free(n);
    }
}

static void refcount_demo(void) {
    LOG("\n=== reference counting ===\n");
    Node *a = node_new(1);
    Node *b = node_new(2);
    a->next = b;
    node_retain(b);
    LOG("a->next=b, so b has 2 refs (owner + a)\n");

    node_release(a);
    LOG("a is gone, b still alive with %d refs\n", b->refs);

    node_release(b);
    LOG("b freed cleanly, no leak, no GC pause\n");

    LOG("\n-- the cycle problem --\n");
    Node *c = node_new(3);
    Node *d = node_new(4);
    c->next = d;
    d->next = c;
    node_retain(d);
    node_retain(c);
    LOG("c<->d cycle, each has 2 refs\n");
    node_release(c);
    node_release(d);
    LOG("external refs dropped. Both nodes still claim %d refs each\n", c->refs);
    LOG("nobody can reach 0 refs, so neither is freed. This is the leak.\n");
    LOG("  (%zu bytes that never come back)\n", 2 * sizeof(Node));
}

// ---------- 4. tracing collector ----------
#define MAX_OBJ 16
typedef struct {
    int alive;
    int marked;
    int value;
    int *edges;
    int edge_count;
} Obj;

static Obj heap[MAX_OBJ];
static int heap_count = 0;

static int obj_new(int value, int edge_count) {
    Obj *o = &heap[heap_count++];
    o->alive = 1;
    o->marked = 0;
    o->value = value;
    o->edge_count = edge_count;
    o->edges = edge_count ? calloc(edge_count, sizeof(int)) : NULL;
    for (int i = 0; i < edge_count; i++) o->edges[i] = -1;
    return heap_count - 1;
}

static void obj_link(int from, int to) {
    Obj *o = &heap[from];
    for (int i = 0; i < o->edge_count; i++) {
        if (o->edges[i] == -1) { o->edges[i] = to; return; }
    }
}

static void mark(int id) {
    if (id < 0 || id >= heap_count) return;
    Obj *o = &heap[id];
    if (o->marked || !o->alive) return;
    o->marked = 1;
    LOG("  mark obj %d (value=%d)\n", id, o->value);
    for (int i = 0; i < o->edge_count; i++) mark(o->edges[i]);
}

static void sweep(void) {
    for (int i = 0; i < heap_count; i++) {
        Obj *o = &heap[i];
        if (o->alive && !o->marked) {
            LOG("  free  obj %d (value=%d)  unreachable from root\n", i, o->value);
            free(o->edges);
            o->alive = 0;
        }
        o->marked = 0;
    }
}

static void gc_demo(void) {
    LOG("\n=== tracing collector (mark and sweep) ===\n");
    heap_count = 0;
    int root = obj_new(10, 2);
    int child = obj_new(11, 1);
    int grandchild = obj_new(12, 0);
    int garbage = obj_new(99, 0);
    obj_link(root, child);
    obj_link(root, grandchild);
    (void)garbage;
    LOG("heap has 4 objects, root holds 2 of them\n");
    mark(root);
    sweep();
    LOG("obj %d (value=99) was unreachable and got collected\n", garbage);
    LOG("the collector traced from the root, so a cycle would still be collected\n");
}

// ---------- 5. linear ownership ----------
static void linear_demo(void) {
    LOG("\n=== linear ownership (compile-time proof) ===\n");
    LOG("C cannot express this. A Rust-style checker proves at compile time:\n");
    LOG("  fn take(s: String) -> u32 { s.len() }   // s moved, not copied\n");
    LOG("  let s = String::from(\"hi\");\n");
    LOG("  let n = take(s);\n");
    LOG("  println!(\"{}\", s);   // ERROR: s was moved\n");
    LOG("The compiler rejects the program, so there is no use-after-free to debug.\n");
    LOG("The cost: the checker must reason about aliases, lifetimes and moves.\n");
}

int main(int argc, char **argv) {
    // Unbuffered stdout, so the output survives the LeakSanitizer report
    // that ends the process on exit.
    setvbuf(stdout, NULL, _IONBF, 0);
    const char *mode = argc > 1 ? argv[1] : "all";
    if (strcmp(mode, "all") == 0 || strcmp(mode, "stack") == 0) stack_vs_heap();
    if (strcmp(mode, "all") == 0 || strcmp(mode, "arena") == 0) arena_demo();
    if (strcmp(mode, "all") == 0 || strcmp(mode, "refcount") == 0) refcount_demo();
    if (strcmp(mode, "all") == 0 || strcmp(mode, "gc") == 0) gc_demo();
    if (strcmp(mode, "all") == 0 || strcmp(mode, "linear") == 0) linear_demo();
    return 0;
}