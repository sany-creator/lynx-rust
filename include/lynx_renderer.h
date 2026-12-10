#ifndef LYNX_RENDERER_H_
#define LYNX_RENDERER_H_

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define LYNX_RENDERER_ABI_VERSION 1u

/* ============================================================================
 * 1. Status Codes
 * ========================================================================== */
typedef uint32_t LynxStatus;

enum {
  LYNX_STATUS_OK                 = 0,
  LYNX_STATUS_INVALID_ARGUMENT   = 1, /* malformed span/utf8, null out-ptr, bad flag */
  LYNX_STATUS_INVALID_RENDERER    = 2, /* stale/unknown/released host or renderer */
  LYNX_STATUS_INVALID_HANDLE     = 3, /* stale/invalid/foreign sign, listener, or sheet */
  LYNX_STATUS_INVALID_OPERATION  = 4, /* cycle, destroy root, host already acquired */
  LYNX_STATUS_WRONG_THREAD       = 5, /* owner-thread API called off owner thread */
  LYNX_STATUS_REENTRANT          = 6, /* disallowed synchronous callback re-entry */
  LYNX_STATUS_UNSUPPORTED        = 7, /* unsupported capability/format/extension */
  LYNX_STATUS_RESOURCE_EXHAUSTED = 8, /* handle table exhausted or OOM */
  LYNX_STATUS_HOST_ERROR         = 9, /* underlying Lynx engine / platform failure */
  LYNX_STATUS_PANIC              = 10,/* C++ exception or Rust unwind caught */
  LYNX_STATUS_INTERNAL_ERROR     = 11,
};

/* ============================================================================
 * 2. Identifiers & Handles
 *
 * - LynxSign: native Lynx Element sign ID (Element::impl_id()). Monotonically
 *   assigned per ElementManager; matches LynxElementQuery::kInvalidSign (-1).
 *   Valid signs are >= 0; LYNX_INVALID_SIGN (-1) denotes "no element".
 * - LynxHost, LynxRenderer, LynxListener, LynxStyleSheet: opaque renderer-scoped
 *   handles where 0 denotes invalid / none.
 * ========================================================================== */
typedef uint64_t LynxHost;
typedef uint64_t LynxRenderer;
typedef int32_t  LynxSign;
typedef uint32_t LynxListener;
typedef uint32_t LynxStyleSheet;

#define LYNX_INVALID_SIGN ((LynxSign)-1)

/* ============================================================================
 * 3. Borrowed Spans & Typed Values (valid strictly for one call)
 *
 * Uniform span rule:
 *   len == 0                -> valid empty span (data may be NULL)
 *   len > 0 && data == NULL -> LYNX_STATUS_INVALID_ARGUMENT
 * ========================================================================== */
typedef struct LynxStr {
  const char* data; /* valid UTF-8 */
  size_t len;
} LynxStr;

typedef struct LynxBytes {
  const uint8_t* data;
  size_t len;
} LynxBytes;

typedef uint32_t LynxValueTag;

enum {
  LYNX_VALUE_NULL  = 0, /* removes attribute / resets style property */
  LYNX_VALUE_BOOL  = 1,
  LYNX_VALUE_I64   = 2,
  LYNX_VALUE_F64   = 3,
  LYNX_VALUE_STR   = 4, /* UTF-8 text */
  LYNX_VALUE_BYTES = 5, /* raw binary */
  LYNX_VALUE_JSON  = 6, /* UTF-8 JSON text for structured objects/arrays */
};

typedef struct LynxValue {
  LynxValueTag tag;
  uint32_t reserved; /* must be 0 */
  union {
    uint8_t boolean; /* 0 or 1 */
    int64_t i64;
    double f64;
    LynxStr str;     /* used by STR and JSON */
    LynxBytes bytes; /* used by BYTES */
  } data;
} LynxValue;

/* ============================================================================
 * 4. Relations, Flags, and Capabilities
 * ========================================================================== */
typedef uint32_t LynxNodeRelation;

enum {
  LYNX_NODE_PARENT       = 1,
  LYNX_NODE_FIRST_CHILD  = 2,
  LYNX_NODE_LAST_CHILD   = 3,
  LYNX_NODE_PREV_SIBLING = 4,
  LYNX_NODE_NEXT_SIBLING = 5,
};

typedef uint32_t LynxEventPhase;

enum {
  LYNX_EVENT_PHASE_NONE      = 0,
  LYNX_EVENT_PHASE_CAPTURING = 1,
  LYNX_EVENT_PHASE_AT_TARGET = 2,
  LYNX_EVENT_PHASE_BUBBLING  = 3,
};

/* Event listener registration flags */
enum {
  LYNX_LISTENER_BUBBLE           = 0u,      /* default: Lynx bind* */
  LYNX_LISTENER_STOP_PROPAGATION = 1u << 0, /* Lynx catch* */
  LYNX_LISTENER_CAPTURE          = 1u << 1, /* Lynx capture-* */
};

/* Dynamic propagation actions writable into LynxDomEvent.out_actions */
enum {
  LYNX_EVENT_ACTION_STOP_PROPAGATION           = 1u << 0,
  LYNX_EVENT_ACTION_STOP_IMMEDIATE_PROPAGATION = 1u << 1,
};

/* Capability bitmask advertised on LynxRendererApi.capabilities */
enum {
  LYNX_CAP_POST         = 1ull << 0, /* thread-safe post() */
  LYNX_CAP_INLINE_STYLE = 1ull << 1, /* O(1) per-property set_style() */
  LYNX_CAP_INVOKE       = 1ull << 2, /* invoke() UI methods / layout queries */
  LYNX_CAP_COMPILED_CSS = 1ull << 3, /* application/vnd.lynx.css-fragment+v1 */
  LYNX_CAP_TEXT_CSS     = 1ull << 4, /* text/css */
};

/* ============================================================================
 * 5. Events & Callbacks
 * ========================================================================== */
typedef uint32_t LynxEventKind;

enum {
  LYNX_EVENT_DOM           = 1,
  LYNX_EVENT_INVOKE_RESULT = 2,
};

typedef struct LynxDomEvent {
  LynxSign target;          /* originating hit sign (LYNX_INVALID_SIGN if unknown) */
  LynxSign current_target;  /* sign owning the listener */
  LynxListener listener;
  LynxEventPhase phase;
  int64_t timestamp_ms;
  uint64_t tag;             /* guest cookie passed to add_event_listener */
  LynxStr name;             /* e.g. "tap", "scroll", "input" */
  LynxStr content_type;     /* e.g. "application/json", or empty */
  LynxBytes payload;
  uint32_t* out_actions;    /* optional writable bitmask of LYNX_EVENT_ACTION_* */
} LynxDomEvent;

typedef struct LynxInvokeResultEvent {
  uint64_t tag;             /* guest cookie passed to invoke */
  LynxStatus call_status;   /* OK or method-level failure */
  uint32_t reserved;
  LynxStr content_type;     /* e.g. "application/json", or empty */
  LynxBytes payload;
} LynxInvokeResultEvent;

typedef struct LynxEvent {
  LynxEventKind kind;
  uint32_t struct_size;
  union {
    LynxDomEvent dom;
    LynxInvokeResultEvent invoke_result;
  } data;
} LynxEvent;

/*
 * Host -> guest mount callback passed to create_renderer().
 * If create_renderer() returns LYNX_STATUS_OK, this callback is guaranteed to
 * run EXACTLY ONCE:
 *   - Live on TASM/owner thread: status == LYNX_STATUS_OK, renderer != 0,
 *     root >= 0, out_app_state != NULL. Guest initializes its UI tree and
 *     stores its opaque TASM-thread state pointer in *out_app_state. Returning
 *     non-OK aborts mounting and tears down the renderer without calling
 *     on_unmount.
 *   - Cancelled before mount (destroy_renderer() or host teardown happened
 *     before mount ran): status == LYNX_STATUS_INVALID_RENDERER, renderer == 0,
 *     root == LYNX_INVALID_SIGN, out_app_state == NULL. Guest MUST only free
 *     init_userdata.
 */
typedef LynxStatus (*LynxOnMount)(
    void* init_userdata,
    LynxRenderer renderer,
    LynxSign root,
    LynxStatus status,
    void** out_app_state);

/*
 * Host -> guest event callback. Always called synchronously on the TASM/owner
 * thread, NEVER reentrantly from inside an API call, and NEVER after
 * on_unmount(). Unknown event kinds must be ignored and return LYNX_STATUS_OK.
 */
typedef LynxStatus (*LynxOnEvent)(
    void* app_state,
    LynxRenderer renderer,
    const LynxEvent* event);

/*
 * Host -> guest unmount callback. Always called on the TASM/owner thread if
 * and only if on_mount() returned LYNX_STATUS_OK with a non-NULL app_state.
 * Host guarantees all pending post() tasks are cancelled before on_unmount()
 * and no further on_event() callbacks run afterwards.
 */
typedef void (*LynxOnUnmount)(void* app_state);

/*
 * Cross-thread task callback passed to post().
 * If post() returns LYNX_STATUS_OK, this callback is guaranteed to run EXACTLY
 * ONCE (and in FIFO order after on_mount()):
 *   - Live on TASM/owner thread: status == LYNX_STATUS_OK, app_state and
 *     renderer are live.
 *   - Cancelled (renderer destroyed, on_mount failed, or host torn down before
 *     execution): status == LYNX_STATUS_INVALID_RENDERER, app_state == NULL,
 *     renderer == 0. The callback MUST only free task_userdata and MUST NOT
 *     touch app_state.
 */
typedef void (*LynxTaskFn)(
    void* app_state,
    LynxRenderer renderer,
    void* task_userdata,
    LynxStatus status);

typedef struct LynxRendererConfig {
  uint32_t struct_size; /* sizeof(LynxRendererConfig) */
  uint32_t flags;       /* reserved, must be 0 */
  void* init_userdata;
  LynxOnMount on_mount;     /* required */
  LynxOnEvent on_event;     /* required */
  LynxOnUnmount on_unmount; /* required */
} LynxRendererConfig;

/* ============================================================================
 * 6. Core Function Table (20 orthogonal primitives)
 *
 * Threading contract:
 *   - THREAD-SAFE (callable from ANY thread):
 *       create_renderer, destroy_renderer, post
 *   - TASM / OWNER-THREAD ONLY (callable only inside on_mount / on_event /
 *     post callbacks on the host's TASM thread):
 *       all other 17 functions and renderer extensions
 * ========================================================================== */
typedef struct LynxRendererApi {
  uint32_t abi_version;  /* == LYNX_RENDERER_ABI_VERSION */
  uint32_t reserved;     /* == 0 */
  size_t struct_size;    /* >= sizeof(LynxRendererApi) */
  uint64_t capabilities; /* bitmask of LYNX_CAP_* */

  /* --- 1. Lifecycle & Extensions (3) --- */
  /* THREAD-SAFE. Reserves host, allocates *out_renderer, and dispatches
   * config->on_mount onto the host's TASM thread (FIFO before any post()). */
  LynxStatus (*create_renderer)(
      LynxHost host,
      const LynxRendererConfig* config,
      LynxRenderer* out_renderer);

  /* THREAD-SAFE. Marks renderer inactive, cancels pending tasks, and runs
   * config->on_unmount + native teardown on the host's TASM thread. */
  LynxStatus (*destroy_renderer)(LynxRenderer renderer);

  /* Queries an optional named, versioned extension table. Returns NULL if
   * unsupported. renderer == 0 queries host-global extensions. */
  const void* (*get_extension)(
      LynxRenderer renderer,
      LynxStr name,
      uint32_t min_version);

  /* --- 2. Tree & Topology — C++ Single Source of Truth (8) --- */
  LynxStatus (*create_element)(
      LynxRenderer renderer,
      LynxStr tag,
      LynxSign* out_sign);

  LynxStatus (*create_raw_text)(
      LynxRenderer renderer,
      LynxStr text,
      LynxSign* out_sign);

  LynxStatus (*set_raw_text)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxStr text);

  /* Appends child to parent. Moves child atomically if already attached. */
  LynxStatus (*append_child)(
      LynxRenderer renderer,
      LynxSign parent,
      LynxSign child);

  /* Inserts child immediately before anchor in anchor's parent. Moves child
   * atomically if already attached. Rejects detached anchor. */
  LynxStatus (*insert_before)(
      LynxRenderer renderer,
      LynxSign anchor,
      LynxSign child);

  /* Detaches element from its current parent (no-op if already detached). */
  LynxStatus (*remove_node)(
      LynxRenderer renderer,
      LynxSign sign);

  /* Detaches (if attached) and recursively destroys element, all descendants,
   * and all listeners in the subtree. Rejects root with INVALID_OPERATION. */
  LynxStatus (*destroy_node)(
      LynxRenderer renderer,
      LynxSign sign);

  /* O(1) topology query. Sets *out_sign = LYNX_INVALID_SIGN when none exists. */
  LynxStatus (*get_related_node)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxNodeRelation relation,
      LynxSign* out_sign);

  /* --- 3. Attributes & Inline Styles (2) --- */
  /* NULL value pointer or LYNX_VALUE_NULL removes the attribute.
   * Handles id, class, data-*, raw style string, and typed component props. */
  LynxStatus (*set_attribute)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxStr name,
      const LynxValue* value);

  /* O(1) single CSS property update (e.g. "width", "opacity", "color").
   * NULL value pointer or LYNX_VALUE_NULL resets the property. */
  LynxStatus (*set_style)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxStr property,
      const LynxValue* value);

  /* --- 4. StyleSheets (2) --- */
  /* content_type e.g. "application/vnd.lynx.css-fragment+v1" or "text/css". */
  LynxStatus (*add_style_sheet)(
      LynxRenderer renderer,
      LynxStr content_type,
      LynxBytes data,
      LynxStyleSheet* out_sheet);

  LynxStatus (*remove_style_sheet)(
      LynxRenderer renderer,
      LynxStyleSheet sheet);

  /* --- 5. Events (2) --- */
  LynxStatus (*add_event_listener)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxStr name,
      uint32_t flags,
      uint64_t tag,
      LynxListener* out_listener);

  LynxStatus (*remove_event_listener)(
      LynxRenderer renderer,
      LynxListener listener);

  /* --- 6. Native UI Methods & Layout Queries (1) --- */
  /* params may be NULL. tag == 0 is fire-and-forget; nonzero delivers
   * LYNX_EVENT_INVOKE_RESULT asynchronously on the owner thread. */
  LynxStatus (*invoke)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxStr method,
      const LynxValue* params,
      uint64_t tag);

  /* --- 7. Commit & Cross-Thread Dispatch (2) --- */
  LynxStatus (*flush)(LynxRenderer renderer);

  /* THREAD-SAFE. Schedules fn(app_state, renderer, task_userdata, status) on
   * the TASM/owner thread (in FIFO order after on_mount) with exactly-once
   * ownership semantics. */
  LynxStatus (*post)(
      LynxRenderer renderer,
      LynxTaskFn fn,
      void* task_userdata);
} LynxRendererApi;

/* ============================================================================
 * 7. Standard Extension: "lynx.element_query" v1 (Read-Only Element Query)
 *
 * Mirrors upstream Lynx `LynxElementQuery` keyed directly by `LynxSign`.
 * Obtained via `api->get_extension(renderer, "lynx.element_query", 1)`.
 * All visitor callbacks run synchronously on the owner thread with borrowed
 * spans/pointers valid strictly for the duration of the visitor invocation.
 * ========================================================================== */
#define LYNX_EXT_ELEMENT_QUERY_NAME "lynx.element_query"
#define LYNX_EXT_ELEMENT_QUERY_VERSION 1u

typedef struct LynxElementPositionInfo {
  float left;
  float top;
  float width;
  float height;
  float padding_left;
  float padding_top;
  float padding_right;
  float padding_bottom;
  float margin_left;
  float margin_top;
  float margin_right;
  float margin_bottom;
  float border_left_width;
  float border_top_width;
  float border_right_width;
  float border_bottom_width;
} LynxElementPositionInfo;

typedef struct LynxElementIdentity {
  LynxSign sign;
  uint32_t reserved; /* 0 */
  LynxStr tag;
  LynxStr id;
} LynxElementIdentity;

typedef void (*LynxIdentityVisitor)(
    void* userdata,
    const LynxElementIdentity* identity);

typedef void (*LynxSignListVisitor)(
    void* userdata,
    const LynxSign* signs,
    size_t count);

typedef void (*LynxValueVisitor)(
    void* userdata,
    const LynxValue* value);

typedef void (*LynxStrVisitor)(
    void* userdata,
    LynxStr text);

typedef struct LynxElementQueryExtV1 {
  uint32_t version;     /* == LYNX_EXT_ELEMENT_QUERY_VERSION (1) */
  uint32_t reserved;    /* == 0 */
  size_t struct_size;   /* >= sizeof(LynxElementQueryExtV1) */

  /* Sets *out_alive to 1 if `sign` refers to a live element, 0 otherwise. */
  LynxStatus (*is_alive)(
      LynxRenderer renderer,
      LynxSign sign,
      uint8_t* out_alive);

  /* Delivers { sign, tag, id } synchronously to `visitor`. */
  LynxStatus (*get_identity)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxIdentityVisitor visitor,
      void* userdata);

  /* Delivers direct child signs in tree order synchronously to `visitor`. */
  LynxStatus (*get_children)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxSignListVisitor visitor,
      void* userdata);

  /* Searches subtree rooted at `root_sign` by id selector.
   * Sets *out_sign = LYNX_INVALID_SIGN when not found. */
  LynxStatus (*find_by_id)(
      LynxRenderer renderer,
      LynxSign root_sign,
      LynxStr id,
      LynxSign* out_sign);

  /* Copies layout box metrics (16 floats) into `*out_info`. */
  LynxStatus (*get_position_info)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxElementPositionInfo* out_info);

  /* Delivers a single attribute's typed LynxValue (LYNX_VALUE_NULL if absent). */
  LynxStatus (*get_attribute)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxStr name,
      LynxValueVisitor visitor,
      void* userdata);

  /* Delivers all exposed attributes as a UTF-8 JSON object string. */
  LynxStatus (*get_attributes_json)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxStrVisitor visitor,
      void* userdata);

  /* Delivers dataset (data-*) as a UTF-8 JSON object string. */
  LynxStatus (*get_dataset_json)(
      LynxRenderer renderer,
      LynxSign sign,
      LynxStrVisitor visitor,
      void* userdata);

  /* Delivers subtree debug snapshot as UTF-8 JSON (LynxElementQuery::ToJSONString). */
  LynxStatus (*to_json)(
      LynxRenderer renderer,
      LynxSign root_sign,
      LynxStrVisitor visitor,
      void* userdata);
} LynxElementQueryExtV1;

/*
 * Single exported symbol. Returns the host's static LynxRendererApi table.
 * Bindings validate abi_version and struct_size transparently to catch
 * mismatched host/guest binaries before reading fields.
 */
typedef const LynxRendererApi* (*LynxRendererGetApiFn)(void);
const LynxRendererApi* lynx_renderer_get_api(void);

#ifdef __cplusplus
} /* extern "C" */
#endif

#endif /* LYNX_RENDERER_H_ */
