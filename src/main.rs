use std::os::fd::AsFd;

use cairo::{Context as CairoContext, Format, ImageSurface};
use tempfile::tempfile;
use wayland_client::{
    delegate_noop,
    protocol::{
        wl_buffer, wl_callback, wl_compositor, wl_keyboard, wl_output,
        wl_registry, wl_seat, wl_shm, wl_shm_pool, wl_surface,
    },
    Connection, Dispatch, QueueHandle,
};
use wayland_protocols::xdg::xdg_output::zv1::client::
    zxdg_output_manager_v1;
use wayland_protocols_wlr::layer_shell::v1::client::{
    zwlr_layer_shell_v1, zwlr_layer_surface_v1,
};
use xkbcommon::xkb;

const STEP_SIZE: i32 = 10;

#[derive(Debug, Clone, Copy)]
struct Color {
    r: f64,
    g: f64,
    b: f64,
    a: f64,
}

impl Color {
    fn new(r: f64, g: f64, b: f64, a: f64) -> Self {
        Self { r, g, b, a }
    }

    fn from_rgba(rgba: u32) -> Self {
        let r = ((rgba >> 24) & 0xFF) as f64 / 255.0;
        let g = ((rgba >> 16) & 0xFF) as f64 / 255.0;
        let b = ((rgba >> 8) & 0xFF) as f64 / 255.0;
        let a = (rgba & 0xFF) as f64 / 255.0;
        Self::new(r, g, b, a)
    }
}

#[derive(Debug, Clone, Copy)]
struct Rect {
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

impl Rect {
    fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self { x, y, width, height }
    }

    fn contains(&self, x: i32, y: i32) -> bool {
        x >= self.x && x < self.x + self.width && y >= self.y && y < self.y + self.height
    }
}

#[derive(Debug)]
struct Buffer {
    surface: ImageSurface,
    buffer: wl_buffer::WlBuffer,
    width: i32,
    height: i32,
    _mmap: memmap2::MmapMut,
    _file: std::fs::File,
}

#[derive(Debug)]
struct Output {
    wl_output: wl_output::WlOutput,
    name: String,
    geometry: Rect,
    scale: i32,
    surface: Option<wl_surface::WlSurface>,
    layer_surface: Option<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1>,
    buffer: Option<Buffer>,
    configured: bool,
}

impl Output {
    fn new(wl_output: wl_output::WlOutput, name: String) -> Self {
        Self {
            wl_output,
            name,
            geometry: Rect::new(0, 0, 1920, 1080),
            scale: 1,
            surface: None,
            layer_surface: None,
            buffer: None,
            configured: false,
        }
    }
}

#[derive(Debug)]
struct Selection {
    start: Option<(i32, i32)>,
    current: (i32, i32),
    active: bool,
}

impl Selection {
    fn new() -> Self {
        Self {
            start: None,
            current: (0, 0),
            active: false,
        }
    }

    fn get_rect(&self) -> Option<Rect> {
        if let Some((start_x, start_y)) = self.start {
            let (end_x, end_y) = self.current;
            let x = start_x.min(end_x);
            let y = start_y.min(end_y);
            let width = (start_x.max(end_x) - x + 1).abs();
            let height = (start_y.max(end_y) - y + 1).abs();
            Some(Rect::new(x, y, width, height))
        } else {
            None
        }
    }
}

struct AppState {
    // Wayland objects
    compositor: Option<wl_compositor::WlCompositor>,
    shm: Option<wl_shm::WlShm>,
    layer_shell: Option<zwlr_layer_shell_v1::ZwlrLayerShellV1>,
    xdg_output_manager: Option<zxdg_output_manager_v1::ZxdgOutputManagerV1>,
    seat: Option<wl_seat::WlSeat>,
    keyboard: Option<wl_keyboard::WlKeyboard>,

    // Outputs
    outputs: Vec<Output>,
    
    // Selection state
    selection: Selection,
    crosshairs: bool,
    running: bool,
    result: Option<Rect>,

    // Colors
    background_color: Color,
    border_color: Color,
    selection_color: Color,
    crosshair_color: Color,

    // Keyboard
    xkb_context: Option<xkb::Context>,
    xkb_keymap: Option<xkb::Keymap>,
    xkb_state: Option<xkb::State>,
}

impl AppState {
    fn new() -> Self {
        Self {
            compositor: None,
            shm: None,
            layer_shell: None,
            xdg_output_manager: None,
            seat: None,
            keyboard: None,
            outputs: Vec::new(),
            selection: Selection::new(),
            crosshairs: true,
            running: true,
            result: None,
            background_color: Color::from_rgba(0xFFFFFF40),
            border_color: Color::from_rgba(0x000000FF),
            selection_color: Color::from_rgba(0x00FF0040),
            crosshair_color: Color::from_rgba(0xFF0000FF),
            xkb_context: None,
            xkb_keymap: None,
            xkb_state: None,
        }
    }

    fn move_cursor(&mut self, dx: i32, dy: i32) {
        self.selection.current.0 = (self.selection.current.0 + dx).max(0);
        self.selection.current.1 = (self.selection.current.1 + dy).max(0);
        
        // 约束到屏幕范围内
        if let Some(output) = self.outputs.first() {
            let max_x = output.geometry.width - 1;
            let max_y = output.geometry.height - 1;
            self.selection.current.0 = self.selection.current.0.min(max_x);
            self.selection.current.1 = self.selection.current.1.min(max_y);
        }
    }

    fn start_selection(&mut self) {
        if self.selection.start.is_none() {
            self.selection.start = Some(self.selection.current);
            self.selection.active = true;
        } else {
            // 完成选择
            self.result = self.selection.get_rect();
            self.running = false;
        }
    }

    fn cancel_selection(&mut self) {
        self.selection.start = None;
        self.selection.active = false;
        self.running = false;
    }

    fn draw_output(&mut self, output_idx: usize) -> Result<(), Box<dyn std::error::Error>> {
        if output_idx >= self.outputs.len() {
            return Ok(());
        }

        let output = &mut self.outputs[output_idx];
        let buffer = match &output.buffer {
            Some(buffer) => buffer,
            None => return Ok(()),
        };

        let ctx = CairoContext::new(&buffer.surface)?;

        // 清除背景
        ctx.set_source_rgba(
            self.background_color.r,
            self.background_color.g,
            self.background_color.b,
            self.background_color.a,
        );
        ctx.paint()?;

        // 绘制十字线
        if self.crosshairs {
            ctx.set_source_rgba(
                self.crosshair_color.r,
                self.crosshair_color.g,
                self.crosshair_color.b,
                self.crosshair_color.a,
            );
            ctx.set_line_width(1.0);

            let (cx, cy) = self.selection.current;
            let cx_local = cx - output.geometry.x;
            let cy_local = cy - output.geometry.y;

            if cx_local >= 0 && cx_local < output.geometry.width {
                // 垂直线
                ctx.move_to(cx_local as f64, 0.0);
                ctx.line_to(cx_local as f64, output.geometry.height as f64);
                ctx.stroke()?;
            }

            if cy_local >= 0 && cy_local < output.geometry.height {
                // 水平线
                ctx.move_to(0.0, cy_local as f64);
                ctx.line_to(output.geometry.width as f64, cy_local as f64);
                ctx.stroke()?;
            }
        }

        // 绘制选区
        if let Some(rect) = self.selection.get_rect() {
            let x_local = rect.x - output.geometry.x;
            let y_local = rect.y - output.geometry.y;

            // 检查选区是否与当前输出相交
            if x_local < output.geometry.width && y_local < output.geometry.height &&
               x_local + rect.width > 0 && y_local + rect.height > 0 {
                
                // 填充选区
                ctx.set_source_rgba(
                    self.selection_color.r,
                    self.selection_color.g,
                    self.selection_color.b,
                    self.selection_color.a,
                );
                ctx.rectangle(
                    x_local as f64,
                    y_local as f64,
                    rect.width as f64,
                    rect.height as f64,
                );
                ctx.fill()?;

                // 绘制边框
                ctx.set_source_rgba(
                    self.border_color.r,
                    self.border_color.g,
                    self.border_color.b,
                    self.border_color.a,
                );
                ctx.set_line_width(2.0);
                ctx.rectangle(
                    x_local as f64,
                    y_local as f64,
                    rect.width as f64,
                    rect.height as f64,
                );
                ctx.stroke()?;
            }
        }

        // 提交表面
        if let Some(surface) = &output.surface {
            surface.attach(Some(&buffer.buffer), 0, 0);
            surface.damage_buffer(0, 0, buffer.width, buffer.height);
            surface.commit();
        }

        Ok(())
    }

    fn create_buffer(&self, width: i32, height: i32, qh: &QueueHandle<AppWrapper>) -> Result<Buffer, Box<dyn std::error::Error>> {
        let shm = self.shm.as_ref().ok_or("No shm")?;
        
        let stride = width * 4;
        let size = stride * height;

        let file = tempfile()?;
        file.set_len(size as u64)?;
        let fd = file.as_fd();

        let pool = shm.create_pool(fd, size, qh, ());
        let buffer = pool.create_buffer(0, width, height, stride, wl_shm::Format::Argb8888, qh, ());

        let mmap = unsafe {
            memmap2::MmapMut::map_mut(&file)?
        };

        let surface = unsafe {
            ImageSurface::create_for_data_unsafe(
                mmap.as_ptr() as *mut u8,
                Format::ARgb32,
                width,
                height,
                stride,
            )?
        };

        Ok(Buffer {
            surface,
            buffer,
            width,
            height,
            _mmap: mmap,
            _file: file,
        })
    }
}

// 应用状态包装器
struct AppWrapper {
    state: AppState,
}

impl AppWrapper {
    fn new() -> Self {
        Self {
            state: AppState::new(),
        }
    }
}

type GlobalState = AppWrapper;

delegate_noop!(AppWrapper: ignore wl_callback::WlCallback);
delegate_noop!(AppWrapper: ignore wl_buffer::WlBuffer);
delegate_noop!(AppWrapper: ignore wl_shm_pool::WlShmPool);

impl Dispatch<wl_registry::WlRegistry, ()> for GlobalState {
    fn event(
        state: &mut Self,
        registry: &wl_registry::WlRegistry,
        event: wl_registry::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            wl_registry::Event::Global { name, interface, version } => {
                let app_state = &mut state.state;
                match interface.as_str() {
                    "wl_compositor" => {
                        app_state.compositor = Some(registry.bind::<wl_compositor::WlCompositor, _, _>(
                            name, version.min(4), qh, ()
                        ));
                    }
                    "wl_shm" => {
                        app_state.shm = Some(registry.bind::<wl_shm::WlShm, _, _>(
                            name, version.min(1), qh, ()
                        ));
                    }
                    "zwlr_layer_shell_v1" => {
                        app_state.layer_shell = Some(registry.bind::<zwlr_layer_shell_v1::ZwlrLayerShellV1, _, _>(
                            name, version.min(1), qh, ()
                        ));
                    }
                    "zxdg_output_manager_v1" => {
                        app_state.xdg_output_manager = Some(registry.bind::<zxdg_output_manager_v1::ZxdgOutputManagerV1, _, _>(
                            name, version.min(2), qh, ()
                        ));
                    }
                    "wl_output" => {
                        let wl_output = registry.bind::<wl_output::WlOutput, _, _>(
                            name, version.min(3), qh, name
                        );
                        let output = Output::new(wl_output, format!("output-{}", name));
                        app_state.outputs.push(output);
                    }
                    "wl_seat" => {
                        app_state.seat = Some(registry.bind::<wl_seat::WlSeat, _, _>(
                            name, version.min(1), qh, ()
                        ));
                    }
                    _ => {}
                }
            }
            wl_registry::Event::GlobalRemove { .. } => {}
            _ => {}
        }
    }
}

delegate_noop!(AppWrapper: ignore wl_compositor::WlCompositor);
delegate_noop!(AppWrapper: ignore wl_shm::WlShm);
delegate_noop!(AppWrapper: ignore zwlr_layer_shell_v1::ZwlrLayerShellV1);
delegate_noop!(AppWrapper: ignore zxdg_output_manager_v1::ZxdgOutputManagerV1);

impl Dispatch<wl_output::WlOutput, u32> for GlobalState {
    fn event(
        state: &mut Self,
        _: &wl_output::WlOutput,
        event: wl_output::Event,
        output_id: &u32,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let app_state = &mut state.state;
        let output_idx = app_state.outputs.iter().position(|o| {
            o.name == format!("output-{}", output_id)
        });

        if let Some(idx) = output_idx {
            match event {
                wl_output::Event::Geometry { x, y, .. } => {
                    app_state.outputs[idx].geometry.x = x;
                    app_state.outputs[idx].geometry.y = y;
                }
                wl_output::Event::Mode { width, height, .. } => {
                    app_state.outputs[idx].geometry.width = width;
                    app_state.outputs[idx].geometry.height = height;
                }
                wl_output::Event::Scale { factor } => {
                    app_state.outputs[idx].scale = factor;
                }
                _ => {}
            }
        }
    }
}

impl Dispatch<wl_seat::WlSeat, ()> for GlobalState {
    fn event(
        state: &mut Self,
        seat: &wl_seat::WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities { capabilities } = event {
            if let wayland_client::WEnum::Value(caps) = capabilities {
                if caps.contains(wl_seat::Capability::Keyboard) {
                    let app_state = &mut state.state;
                    app_state.keyboard = Some(seat.get_keyboard(qh, ()));
                }
            }
        }
    }
}

impl Dispatch<wl_keyboard::WlKeyboard, ()> for GlobalState {
    fn event(
        state: &mut Self,
        _: &wl_keyboard::WlKeyboard,
        event: wl_keyboard::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        let app_state = &mut state.state;
        
        match event {
            wl_keyboard::Event::Keymap { format, fd: _, size: _ } => {
                if format == wayland_client::WEnum::Value(wl_keyboard::KeymapFormat::XkbV1) {
                    // 读取 keymap
                    let context = xkb::Context::new(xkb::CONTEXT_NO_FLAGS);
                    app_state.xkb_context = Some(context);
                }
            }
            wl_keyboard::Event::Key { key, state: key_state, .. } => {
                if key_state == wayland_client::WEnum::Value(wl_keyboard::KeyState::Pressed) {
                    // println!("Key pressed: {} (0x{:x})", key, key);
                    
                    match key {
                        // 标准键码映射 (基于 X11 keycodes)
                        1 => app_state.cancel_selection(),   // Escape
                        103 => app_state.move_cursor(0, -STEP_SIZE), // Up Arrow
                        108 => app_state.move_cursor(0, STEP_SIZE),  // Down Arrow
                        105 => app_state.move_cursor(-STEP_SIZE, 0), // Left Arrow
                        106 => app_state.move_cursor(STEP_SIZE, 0),  // Right Arrow
                        28 => app_state.start_selection(),   // Enter
                        57 => app_state.start_selection(),   // Space
                        
                        // 根据观察到的错误行为，也支持这些键码
                        
                        9 => app_state.cancel_selection(),   // Escape
                        111 => app_state.move_cursor(0, -STEP_SIZE), // Up Arrow
                        116 => app_state.move_cursor(0, STEP_SIZE),  // Down Arrow
                        113 => app_state.move_cursor(-STEP_SIZE, 0), // Left Arrow
                        114 => app_state.move_cursor(STEP_SIZE, 0),  // Right Arrow
                        36 => app_state.start_selection(),   // Enter
                        65 => app_state.start_selection(),   // Space
                        _ => {
                            //println!("Unhandled key code: {} - try pressing Escape(9), Arrows(111-114), Enter(36), Space(65)", key);
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

delegate_noop!(AppWrapper: ignore wl_surface::WlSurface);

impl Dispatch<zwlr_layer_surface_v1::ZwlrLayerSurfaceV1, usize> for GlobalState {
    fn event(
        state: &mut Self,
        layer_surface: &zwlr_layer_surface_v1::ZwlrLayerSurfaceV1,
        event: zwlr_layer_surface_v1::Event,
        output_idx: &usize,
        _: &Connection,
        qh: &QueueHandle<Self>,
    ) {
        match event {
            zwlr_layer_surface_v1::Event::Configure { serial, width, height } => {
                layer_surface.ack_configure(serial);
                
                let app_state = &mut state.state;
                if *output_idx < app_state.outputs.len() {
                    app_state.outputs[*output_idx].configured = true;
                    
                    // 创建缓冲区
                    if let Ok(buffer) = app_state.create_buffer(width as i32, height as i32, &qh) {
                        app_state.outputs[*output_idx].buffer = Some(buffer);
                    }
                }
            }
            zwlr_layer_surface_v1::Event::Closed => {
                let app_state = &mut state.state;
                app_state.running = false;
            }
            _ => {}
        }
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    //println!("Starting rksl...");
    
    let conn = match Connection::connect_to_env() {
        Ok(conn) => {
            //println!("Connected to Wayland");
            conn
        }
        Err(e) => {
            eprintln!("Failed to connect to Wayland: {}", e);
            return Err(e.into());
        }
    };
    
    let mut event_queue = conn.new_event_queue();
    let qh = event_queue.handle();
    
    let mut state = AppWrapper::new();
    //println!("Created app state");

    // 绑定全局对象
    let _registry = conn.display().get_registry(&qh, ());
    //println!("Got registry");
    
    // 获取基本对象
    event_queue.roundtrip(&mut state)?;
    //println!("Completed roundtrip");

    // 设置层表面
    {
        let app_state = &mut state.state;
        //println!("Setting up layer surfaces...");
        
        if app_state.outputs.is_empty() {
            eprintln!("No outputs found");
            return Ok(());
        }
        //println!("Found {} outputs", app_state.outputs.len());

        let compositor = app_state.compositor.as_ref().ok_or("No compositor")?;
        let layer_shell = app_state.layer_shell.as_ref().ok_or("No layer shell")?;
        //println!("Got compositor and layer shell");

        for (i, output) in app_state.outputs.iter_mut().enumerate() {
            //println!("Creating surface for output {}", i);
            let surface = compositor.create_surface(&qh, ());
            let layer_surface = layer_shell.get_layer_surface(
                &surface,
                Some(&output.wl_output),
                zwlr_layer_shell_v1::Layer::Overlay,
                "rksl".to_string(),
                &qh,
                i,
            );
            //println!("Created layer surface for output {}", i);

            layer_surface.set_anchor(
                zwlr_layer_surface_v1::Anchor::Top |
                zwlr_layer_surface_v1::Anchor::Left |
                zwlr_layer_surface_v1::Anchor::Right |
                zwlr_layer_surface_v1::Anchor::Bottom
            );
            layer_surface.set_keyboard_interactivity(
                zwlr_layer_surface_v1::KeyboardInteractivity::Exclusive
            );
            layer_surface.set_exclusive_zone(-1);

            surface.commit();

            output.surface = Some(surface);
            output.layer_surface = Some(layer_surface);
        }

        // 设置初始光标位置到屏幕中心
        if let Some(output) = app_state.outputs.first() {
            app_state.selection.current = (
                output.geometry.width / 2,
                output.geometry.height / 2,
            );
        }
    }

    event_queue.roundtrip(&mut state)?;

    // 主循环
    loop {
        let should_exit = {
            let app_state = &state.state;
            !app_state.running
        };

        if should_exit {
            break;
        }

        event_queue.blocking_dispatch(&mut state)?;

        // 重绘所有输出
        {
            let app_state = &mut state.state;
            for i in 0..app_state.outputs.len() {
                if app_state.outputs[i].configured {
                    let _ = app_state.draw_output(i);
                }
            }
        }
    }

    // 输出结果
    {
        let app_state = &state.state;
        if let Some(rect) = app_state.result {
            println!("{},{} {}x{}", rect.x, rect.y, rect.width, rect.height);
        }
    }

    Ok(())
}
