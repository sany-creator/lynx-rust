#![forbid(unsafe_code)]
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

use lynx_host::WindowConfig;
use lynx_leptos::{
    ev,
    html::{self, *},
    prelude::*,
};

#[derive(Clone, Debug)]
struct Snapshot {
    id: u64,
    value: i64,
}

fn counter_app() -> impl IntoView {
    let (count, set_count) = signal(0_i64);
    let (step, set_step) = signal(1_i64);
    let (snapshots, set_snapshots) = signal(Vec::<Snapshot>::new());
    let (next_id, set_next_id) = signal(1_u64);

    let double = Memo::new(move |_| count.get() * 2);
    let parity = Memo::new(move |_| {
        if count.get() % 2 == 0 {
            "偶数"
        } else {
            "奇数"
        }
    });

    let step_button = move |value: i64| {
        button()
            .class("step-btn")
            .class(("active", move || step.get() == value))
            .on(ev::click, move |_| set_step.set(value))
            .child(
                span()
                    .class("step-label")
                    .class(("active", move || step.get() == value))
                    .child(format!("步长 {value}")),
            )
    };

    html::main().class("page").child(
        div().class("card").child((
            h1().class("title").child("Leptos × Lynx 原生计数器"),
            p().class("subtitle")
                .child("reactive_graph 细粒度更新 · 外部编译 CSS · LynxEngine 渲染"),
            div().class("counter-row").child((
                button()
                    .class("counter-btn")
                    .aria_label("减少")
                    .on(ev::click, move |_| set_count.update(|n| *n -= step.get()))
                    .child(span().class("counter-btn-text").child("−")),
                output()
                    .class("counter-value")
                    .class(("positive", move || count.get() > 0))
                    .class(("negative", move || count.get() < 0))
                    .child(count),
                button()
                    .class("counter-btn primary")
                    .aria_label("增加")
                    .on(ev::click, move |_| set_count.update(|n| *n += step.get()))
                    .child(span().class("counter-btn-text light").child("+")),
            )),
            div().class("controls").child((
                div()
                    .class("row")
                    .child((step_button(1), step_button(5), step_button(10))),
                show_when(
                    move || count.get() != 0,
                    move || {
                        button()
                            .class("reset-btn")
                            .on(ev::click, move |_| set_count.set(0))
                            .child(span().class("reset-label").child("归零"))
                    },
                ),
            )),
            dl().class("stats").child((
                div().class("stat-col").child((
                    dt().class("stat-label").child("两倍值"),
                    dd().class("stat-value").child(double),
                )),
                div().class("stat-col").child((
                    dt().class("stat-label").child("奇偶性"),
                    dd().class("stat-value").child(parity),
                )),
            )),
            div().class("section-header").child((
                span().class("section-title").child((
                    "快照记录 (",
                    move || snapshots.get().len(),
                    ")",
                )),
                div().class("row").child((
                    button()
                        .class("snapshot-btn")
                        .on(ev::click, move |_| {
                            let id = next_id.get();
                            set_next_id.set(id + 1);
                            let value = count.get();
                            set_snapshots.update(|list| list.push(Snapshot { id, value }));
                        })
                        .child(span().class("snapshot-btn-text").child("记录当前值")),
                    show_when(
                        move || snapshots.get().len() >= 2,
                        move || {
                            button()
                                .class("reverse-btn")
                                .on(ev::click, move |_| {
                                    set_snapshots.update(|list| list.reverse())
                                })
                                .child(span().class("reverse-btn-text").child("倒序"))
                        },
                    ),
                )),
            )),
            ul().class("snapshot-list").child(for_each(
                move || snapshots.get(),
                |snap| snap.id,
                move |snap| {
                    let snap_id = snap.id;
                    li().class("snapshot-item").child((
                        span()
                            .class("snapshot-text")
                            .child(format!("#{} → {}", snap.id, snap.value)),
                        button()
                            .class("delete-btn")
                            .on(ev::click, move |_| {
                                set_snapshots.update(|list| list.retain(|s| s.id != snap_id));
                            })
                            .child(span().class("delete-btn-text").child("删除")),
                    ))
                },
            )),
        )),
    )
}

fn main() {
    lynx_host::run_window(
        WindowConfig::default()
            .with_title("Leptos × Lynx")
            .with_size(460.0, 680.0)
            .with_min_size(360.0, 520.0),
        LeptosApp::new(counter_app)
            .with_compiled_css(include_bytes!(concat!(env!("OUT_DIR"), "/app.lynx.css"))),
    );
}
