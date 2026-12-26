use super::*;
const NAV: [&str; 6] = [
    "Chats",
    "Actividad",
    "Conexiones",
    "Proveedores",
    "Ajustes",
    "Resumen",
];

pub fn bot_status(p: Panel, telegram: bool) -> impl IntoView {
    let key = if telegram { "telegram" } else { "discord" };
    move || {
        let status = p.live.get();
        let cfg = p.data.with_untracked(|d| d["settings"].clone());
        let bot = &status["bots"][key];
        let online = yes(&bot["online"]);
        let label = if !yes(&cfg[if telegram {
            "TELEGRAM_BOT_TOKEN"
        } else {
            "DISCORD_BOT_TOKEN"
        }]) {
            "Sin configurar"
        } else if status.is_null() {
            "Estado desconocido"
        } else if !yes(&status["running"]) {
            "Servicio detenido"
        } else if telegram && yes(&cfg["webhook"]) {
            "Webhook configurado"
        } else if !telegram && cfg["DISCORD_GATEWAY_ENABLED"] == "false" {
            "Desactivado"
        } else if online {
            "Conectado"
        } else if bot.is_null() {
            "Esperando conexión"
        } else {
            "Sin respuesta reciente"
        };
        let name = text(&bot["name"]);
        let name = if name.is_empty() {
            name
        } else if telegram {
            format!("@{} · ", name.trim_start_matches('@'))
        } else {
            format!("{name} · ")
        };
        view! {<small class="status" class:online=online>{name}{label}</small>}
    }
}

pub fn tabs(current: RwSignal<usize>, labels: &'static [&'static str]) -> impl IntoView {
    view! {<div class="prefs">{labels.iter().enumerate().map(|(i,l)|view!{
        <button type="button" class:picked=move||current.get()==i aria-pressed=move||(current.get()==i).to_string() on:click=move |_|current.set(i)>{*l}</button>
    }).collect_view()}</div>}
}

pub fn layout(p: Panel) -> impl IntoView {
    let light = RwSignal::new(
        window()
            .local_storage()
            .ok()
            .flatten()
            .and_then(|s| s.get_item("quip.theme").ok().flatten())
            .is_some_and(|t| t == "light"),
    );
    let theme = move |_| {
        light.update(|v| *v = !*v);
        if let Ok(Some(storage)) = window().local_storage() {
            let _ = storage.set_item(
                "quip.theme",
                if light.get_untracked() {
                    "light"
                } else {
                    "dark"
                },
            );
        }
    };
    let selected = RwSignal::new(String::new());
    let tab = RwSignal::new(0usize);
    let provider_tab = RwSignal::new(0usize);
    // Refresh just the connection labels. Replacing the whole snapshot would
    // destroy unfinished edits and input focus.
    if let Ok(timer) = set_interval_with_handle(
        move || {
            if p.busy.get_untracked() || p.token.get_untracked().is_empty() {
                return;
            }
            spawn_local(async move {
                let token = p.token.get_untracked();
                let result = p.request(json!({"op":"status"})).await;
                if !p.busy.get_untracked() && p.token.get_untracked() == token {
                    p.live.set(result.unwrap_or(Value::Null));
                }
            });
        },
        std::time::Duration::from_secs(20),
    ) {
        on_cleanup(move || timer.clear());
    }
    view! {
        <div class="desk" class:light=move ||light.get()>
            <header class="top">
                {mark()}
                <nav class="nav" aria-label="Panel">{NAV.into_iter().map(|name|view!{
                    <button class:selected=move||p.page.get()==name on:click=move |_|p.navigate(name)>{name}</button>
                }).collect_view()}</nav>
                <div class="actions flex">
                    <button on:click=move |_|p.act(json!({"op":"snapshot"}))>"Actualizar"</button>
                    <button on:click=theme>{move||if light.get(){"Oscuro"}else{"Claro"}}</button>
                    <button on:click=move |_|p.act(json!({"op":"logout"}))>"Salir"</button>
                </div>
            </header>
            <main>{move||{
                let data=p.data.get();
                if data.is_null(){return view!{<p class="sheet">"Cargando configuración…"</p>}.into_any()}
                let page=if yes(&data["ready"]){p.page.get()}else{"Inicio"};
                if page=="Chats"{return chats::page(p,&data,tab,selected).into_any()}
                let body=match page{
                    "Resumen"=>overview(p,&data).into_any(),
                    "Actividad"=>activity(p,&data).into_any(),
                    "Proveedores"=>providers::page(p,&data["settings"],provider_tab).into_any(),
                    _=>settings::page(p,page,&data).into_any()
                };
                view!{<section class="sheet">{body}</section>}.into_any()
            }}</main>
            {move||{let v=p.dialog.get();(!v.is_null()).then(||invite(p,v))}}
        </div>
    }
}
fn overview(p: Panel, data: &Value) -> impl IntoView {
    let cfg = &data["settings"];
    let links = data["links"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    let active = links.iter().filter(|v| yes(&v["active"])).count();
    let ai = cfg["AI_ENABLED"] == "true";
    view! {
        <div class="bar"><div><h1>"Resumen"</h1><p>"Estado de la instancia al actualizar el panel."</p></div><button class="primary" on:click=move |_|p.modal()>"＋ Vincular chat"</button></div>
        <article class="card pad"><h2>"Servicio de traducción"</h2>
            <p>{move||if yes(&p.live.get()["running"]){"Servicio en ejecución"}else{"Servicio detenido o sin conexión con el panel"}}</p>
            {["Telegram","Discord"].into_iter().map(|name|view!{
                <div class="line">{chats::badge(name=="Telegram")}<strong>{name}</strong>{bot_status(p,name=="Telegram")}<button class="right" on:click=move |_|p.navigate("Conexiones")>"Configurar"</button></div>
            }).collect_view()}
            <div class="line"><strong>"Traducción"</strong>{if ai{providers::display(&text(&cfg["effective_model"]))}else{"Desactivada".into()}}<button class="right" on:click=move |_|p.navigate("Proveedores")>"Configurar"</button></div>
        </article>
        <article class="card pad"><h2>"Conversaciones vinculadas"</h2>
            <p>{format!("{} en total · {active} con traducción habilitada. Se necesitan un bot conectado y un proveedor activo para traducir.",links.len())}</p>
            <button on:click=move |_|p.navigate("Chats")>"Ver conversaciones"</button>
        </article>
    }
}
fn activity(p: Panel, data: &Value) -> impl IntoView {
    let stats = data["stats"].as_array().cloned().unwrap_or_default();
    let total: i64 = stats.iter().map(|s| s[1].as_i64().unwrap_or(0)).sum();
    let failures: i64 = stats.iter().map(|s| s[2].as_i64().unwrap_or(0)).sum();
    let count = data["links"].as_array().map_or(0, Vec::len);
    view! {
        <div class="bar"><div><h1>{p.page.get_untracked()}</h1><p>"Últimas 24 horas · Datos agregados sin contenido de mensajes"</p></div><button class="primary" on:click=move |_|p.modal()>"＋ Vincular chat"</button></div>
        <div class="metrics">{[("Conversaciones",count as i64),("Traducciones",total),("Fallidas o rechazadas",failures)].into_iter().map(|(l,n)|view!{<div class="card pad"><small>{l}</small><h1>{n}</h1></div>}).collect_view()}</div>
        <article class="card pad"><h2>"Rendimiento por plataforma"</h2>
        {stats.is_empty().then(||view!{<p>"Todavía no se han registrado traducciones en este período."</p>})}
        {stats.into_iter().map(|s|view!{<div class="line"><strong>{text(&s[0])}</strong><span>{format!("{} aceptadas · {} fallos · {} ms en promedio",s[1],s[2],s[3])}</span></div>}).collect_view()}
        <p>"Los costes se consultan en el proveedor. Quip no estima importes sin datos de facturación."</p></article>
    }
}
fn invite(p: Panel, v: Value) -> impl IntoView {
    let url = text(&v["url"]);
    let telegram = v["platform"] == "telegram";
    let choose = yes(&v["choose"]);
    let cfg = p.data.get_untracked()["settings"].clone();
    view! {
        <div class="shade"><div class="card pad modal" role="dialog" aria-modal="true" aria-label="Vincular chat">
            <div class="bar"><h2>"Vincular chat"</h2><button aria-label="Cerrar" class="flat" on:click=move |_|p.dialog.set(Value::Null)>"✕"</button></div>
            {if choose{view!{
                <p>"Genera una invitación para un administrador. Caduca en 15 minutos y se puede usar una sola vez."</p>
                {["Telegram","Discord"].into_iter().map(|name|{
                    let ready=yes(&cfg[format!("{}_BOT_TOKEN",name.to_uppercase())]);
                    view!{<button class="choice" disabled=move||p.busy.get() on:click=move |_|if ready{p.act(json!({"op":"invite","platform":name.to_lowercase()}))}else{p.navigate("Conexiones")}>{chats::badge(name=="Telegram")}{name}<small class="right">{if ready{"Generar →"}else{"Configurar →"}}</small></button>}
                }).collect_view()}
            }.into_any()}else{view!{
                <p>{if telegram{"Abre el enlace como administrador y elige el grupo. Si Quip ya está dentro, usa el comando."}else{"Instala el bot y luego usa este comando en el canal elegido como administrador."}}</p>
                <img class="qr" src=text(&v["qr"]) alt="Código QR de invitación"/>
                <a class="primary" target="_blank" rel="noopener noreferrer" href=url>{if telegram{"Abrir Telegram ↗"}else{"Abrir Discord ↗"}}</a>
                <input aria-label="Comando de vinculación" readonly value=text(&v["command"])/>
                <small>"Usa el código en privado. Caduca en 15 minutos. Actualiza la lista después de vincular."</small>
            }.into_any()}}
        </div></div>
    }
}
