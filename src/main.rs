use gpui_kit::{AppContext as _, Bounds, TitlebarOptions, WindowBounds, WindowOptions, px, size};

mod app;
mod curl;
mod history;
mod http_client;
mod logger;
mod request;
mod response;
mod settings;
mod settings_view;
mod ui;
mod utils;
mod vim;
mod vim_editor;

use app::Resto;

fn main() -> anyhow::Result<()> {
	logger::initialize_logging()?;
	let runtime = tokio::runtime::Runtime::new()?;
	let runtime_handle = runtime.handle().clone();

	gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(move |cx| {
		gpui_kit::init(cx);
		cx.on_window_closed(|cx, _| cx.quit()).detach();

		let options = WindowOptions {
			titlebar: Some(TitlebarOptions { title: Some(env!("CARGO_PKG_NAME").into()), ..Default::default() }),
			window_bounds: Some(WindowBounds::Windowed(Bounds::centered(None, size(px(1280.), px(820.)), cx))),
			..Default::default()
		};

		if let Err(error) =
			gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Resto::new(runtime_handle, window, cx)))
		{
			tracing::error!("failed to open window: {error}");
			cx.quit();
		}
	});

	Ok(())
}
