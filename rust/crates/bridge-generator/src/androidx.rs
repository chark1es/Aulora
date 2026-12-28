//! The AndroidX members that Rust calls. RecyclerView ships inside the APK, so
//! the shrinker keeps exactly these names and is free with everything else.

use super::*;

pub const RECYCLER: Type = Type("androidx.recyclerview.widget.RecyclerView", "RecyclerView");
pub const ADAPTER: Type = Type(
    "androidx.recyclerview.widget.RecyclerView$Adapter",
    "Adapter",
);
pub const HOLDER: Type = Type(
    "androidx.recyclerview.widget.RecyclerView$ViewHolder",
    "ViewHolder",
);
pub const ON_SCROLL: Type = Type(
    "androidx.recyclerview.widget.RecyclerView$OnScrollListener",
    "OnScrollListener",
);
pub const ON_TOUCH: Type = Type(
    "androidx.recyclerview.widget.RecyclerView$OnItemTouchListener",
    "OnItemTouchListener",
);
const LAYOUT: Type = Type(
    "androidx.recyclerview.widget.RecyclerView$LayoutManager",
    "LayoutManager",
);
const ANIMATOR: Type = Type(
    "androidx.recyclerview.widget.RecyclerView$ItemAnimator",
    "ItemAnimator",
);
const DECORATION: Type = Type(
    "androidx.recyclerview.widget.RecyclerView$ItemDecoration",
    "ItemDecoration",
);
const CONTEXT: Type = Type("android.content.Context", "Context");
const DRAWABLE: Type = Type("android.graphics.drawable.Drawable", "Drawable");

const NAMED: Library = Library {
    ty: Type("", ""),
    is: &[],
    constructors: &[],
    methods: &[],
    fields: &[],
};

pub const LIBRARIES: &[Library] = &[
    Library {
        ty: RECYCLER,
        is: &[GROUP, VIEW],
        constructors: &[&[pass(CONTEXT, "context")]],
        methods: &[
            event("setAdapter", &[pass(ADAPTER, "adapter")]),
            event("setLayoutManager", &[pass(LAYOUT, "layout")]),
            event("setItemAnimator", &[pass(ANIMATOR, "animator")]),
            event("addItemDecoration", &[pass(DECORATION, "decoration")]),
            event("addOnScrollListener", &[pass(ON_SCROLL, "listener")]),
            event("clearOnScrollListeners", &[]),
            event("addOnItemTouchListener", &[pass(ON_TOUCH, "listener")]),
            event("stopScroll", &[]),
            question(VIEW, "findContainingItemView", &[pass(VIEW, "view")]),
            question(INT, "getChildAdapterPosition", &[pass(VIEW, "row")]),
            question(HOLDER, "findViewHolderForItemId", &[pass(LONG, "id")]),
        ],
        ..NAMED
    },
    Library {
        ty: ADAPTER,
        methods: &[
            event("setHasStableIds", &[pass(BOOLEAN, "stable")]),
            event(
                "notifyItemRangeChanged",
                &[pass(INT, "start"), pass(INT, "count")],
            ),
            event(
                "notifyItemRangeInserted",
                &[pass(INT, "start"), pass(INT, "count")],
            ),
            event(
                "notifyItemRangeRemoved",
                &[pass(INT, "start"), pass(INT, "count")],
            ),
            event("notifyDataSetChanged", &[]),
        ],
        ..NAMED
    },
    Library {
        ty: HOLDER,
        methods: &[question(LONG, "getItemId", &[])],
        fields: &[pass(VIEW, "itemView")],
        ..NAMED
    },
    Library {
        ty: Type(
            "androidx.recyclerview.widget.LinearLayoutManager",
            "LinearLayoutManager",
        ),
        is: &[LAYOUT],
        constructors: &[&[pass(CONTEXT, "context")]],
        methods: &[
            event("setStackFromEnd", &[pass(BOOLEAN, "stack")]),
            event("scrollToPosition", &[pass(INT, "position")]),
            event(
                "scrollToPositionWithOffset",
                &[pass(INT, "position"), pass(INT, "offset")],
            ),
            question(INT, "findFirstVisibleItemPosition", &[]),
            question(INT, "findLastVisibleItemPosition", &[]),
            question(VIEW, "findViewByPosition", &[pass(INT, "position")]),
        ],
        ..NAMED
    },
    Library {
        ty: Type(
            "androidx.recyclerview.widget.DividerItemDecoration",
            "DividerItemDecoration",
        ),
        is: &[DECORATION],
        constructors: &[&[pass(CONTEXT, "context"), pass(INT, "orientation")]],
        methods: &[event("setDrawable", &[pass(DRAWABLE, "drawable")])],
        ..NAMED
    },
    Library {
        ty: LAYOUT,
        ..NAMED
    },
    Library {
        ty: ANIMATOR,
        ..NAMED
    },
    Library {
        ty: DECORATION,
        ..NAMED
    },
    Library {
        ty: ON_SCROLL,
        ..NAMED
    },
    Library {
        ty: ON_TOUCH,
        ..NAMED
    },
];
