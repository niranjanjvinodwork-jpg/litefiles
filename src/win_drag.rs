//! Zero-dependency native Windows OLE drag-and-drop source (`CF_HDROP`).
//! Enables dragging files and folders out of `litefiles` onto external apps
//! such as NotchRS, Windows Explorer, Desktop, browsers, and chat apps.

#[cfg(windows)]
mod imp {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use std::path::{Path, PathBuf};
    use std::ptr;
    use std::sync::atomic::{AtomicU32, Ordering};

    const S_OK: i32 = 0;
    const E_NOINTERFACE: i32 = 0x8000_4002_u32 as i32;
    const E_NOTIMPL: i32 = 0x8000_4001_u32 as i32;
    const E_OUTOFMEMORY: i32 = 0x8007_000E_u32 as i32;
    const DV_E_FORMATETC: i32 = 0x8004_0064_u32 as i32;
    const DV_E_TYMED: i32 = 0x8004_0069_u32 as i32;
    const DRAGDROP_S_DROP: i32 = 0x0004_0100_u32 as i32;
    const DRAGDROP_S_CANCEL: i32 = 0x0004_0101_u32 as i32;
    const DRAGDROP_S_USEDEFAULTCURSORS: i32 = 0x0004_0102_u32 as i32;

    const DROPEFFECT_COPY: u32 = 1;
    const DROPEFFECT_MOVE: u32 = 2;
    const DROPEFFECT_LINK: u32 = 4;
    const MK_LBUTTON: u32 = 0x0001;

    const CF_HDROP: u16 = 15;
    const DVASPECT_CONTENT: u32 = 1;
    const TYMED_HGLOBAL: u32 = 1;
    const GMEM_MOVEABLE: u32 = 0x0002;
    const GMEM_ZEROINIT: u32 = 0x0040;

    #[repr(C)]
    #[derive(Clone, Copy, PartialEq, Eq)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    const IID_IUNKNOWN: Guid = Guid {
        data1: 0x0000_0000,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };
    const IID_IDROP_SOURCE: Guid = Guid {
        data1: 0x0000_0121,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };
    const IID_IDATA_OBJECT: Guid = Guid {
        data1: 0x0000_010E,
        data2: 0x0000,
        data3: 0x0000,
        data4: [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    };

    #[repr(C)]
    struct DropFiles {
        p_files: u32,
        pt_x: i32,
        pt_y: i32,
        f_nc: i32,
        f_wide: i32,
    }

    #[repr(C)]
    struct FormatEtc {
        cf_format: u16,
        ptd: *mut c_void,
        dw_aspect: u32,
        lindex: i32,
        tymed: u32,
    }

    #[repr(C)]
    struct StgMedium {
        tymed: u32,
        h_global: *mut c_void,
        p_unk_for_release: *mut c_void,
    }

    #[link(name = "ole32")]
    unsafe extern "system" {
        fn OleInitialize(pv_reserved: *mut c_void) -> i32;
        fn OleUninitialize();
        fn DoDragDrop(
            p_data_obj: *mut c_void,
            p_drop_source: *mut c_void,
            dw_oke_effects: u32,
            pdw_effect: *mut u32,
        ) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GlobalAlloc(u_flags: u32, dw_bytes: usize) -> *mut c_void;
        fn GlobalLock(h_mem: *mut c_void) -> *mut c_void;
        fn GlobalUnlock(h_mem: *mut c_void) -> i32;
        fn GlobalFree(h_mem: *mut c_void) -> *mut c_void;
    }

    // ---- IDropSource ----

    #[repr(C)]
    struct DropSourceVtbl {
        query_interface: unsafe extern "system" fn(*mut DropSource, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut DropSource) -> u32,
        release: unsafe extern "system" fn(*mut DropSource) -> u32,
        query_continue_drag: unsafe extern "system" fn(*mut DropSource, i32, u32) -> i32,
        give_feedback: unsafe extern "system" fn(*mut DropSource, u32) -> i32,
    }

    #[repr(C)]
    struct DropSource {
        vtbl: *const DropSourceVtbl,
        refs: AtomicU32,
    }

    static DROP_SOURCE_VTBL: DropSourceVtbl = DropSourceVtbl {
        query_interface: ds_query_interface,
        add_ref: ds_add_ref,
        release: ds_release,
        query_continue_drag: ds_query_continue_drag,
        give_feedback: ds_give_feedback,
    };

    unsafe extern "system" fn ds_query_interface(
        this: *mut DropSource,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32 {
        unsafe {
            if ppv.is_null() {
                return E_NOINTERFACE;
            }
            if !riid.is_null() && (*riid == IID_IUNKNOWN || *riid == IID_IDROP_SOURCE) {
                *ppv = this as *mut c_void;
                ds_add_ref(this);
                S_OK
            } else {
                *ppv = ptr::null_mut();
                E_NOINTERFACE
            }
        }
    }

    unsafe extern "system" fn ds_add_ref(this: *mut DropSource) -> u32 {
        unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
    }

    unsafe extern "system" fn ds_release(this: *mut DropSource) -> u32 {
        unsafe {
            let prev = (*this).refs.fetch_sub(1, Ordering::AcqRel);
            if prev == 1 {
                drop(Box::from_raw(this));
            }
            prev - 1
        }
    }

    unsafe extern "system" fn ds_query_continue_drag(
        _this: *mut DropSource,
        f_escape_pressed: i32,
        grf_key_state: u32,
    ) -> i32 {
        if f_escape_pressed != 0 {
            DRAGDROP_S_CANCEL
        } else if (grf_key_state & MK_LBUTTON) == 0 {
            DRAGDROP_S_DROP
        } else {
            S_OK
        }
    }

    unsafe extern "system" fn ds_give_feedback(_this: *mut DropSource, _dw_effect: u32) -> i32 {
        DRAGDROP_S_USEDEFAULTCURSORS
    }

    // ---- IDataObject (CF_HDROP) ----

    #[repr(C)]
    struct DataObjectVtbl {
        query_interface: unsafe extern "system" fn(*mut DataObject, *const Guid, *mut *mut c_void) -> i32,
        add_ref: unsafe extern "system" fn(*mut DataObject) -> u32,
        release: unsafe extern "system" fn(*mut DataObject) -> u32,
        get_data: unsafe extern "system" fn(*mut DataObject, *const FormatEtc, *mut StgMedium) -> i32,
        get_data_here: unsafe extern "system" fn(*mut DataObject, *const FormatEtc, *mut StgMedium) -> i32,
        query_get_data: unsafe extern "system" fn(*mut DataObject, *const FormatEtc) -> i32,
        get_canonical_format_etc: unsafe extern "system" fn(*mut DataObject, *const FormatEtc, *mut FormatEtc) -> i32,
        set_data: unsafe extern "system" fn(*mut DataObject, *const FormatEtc, *mut StgMedium, i32) -> i32,
        enum_format_etc: unsafe extern "system" fn(*mut DataObject, u32, *mut *mut c_void) -> i32,
        d_advise: unsafe extern "system" fn(*mut DataObject, *const FormatEtc, u32, *mut c_void, *mut u32) -> i32,
        d_unadvise: unsafe extern "system" fn(*mut DataObject, u32) -> i32,
        enum_d_advise: unsafe extern "system" fn(*mut DataObject, *mut *mut c_void) -> i32,
    }

    #[repr(C)]
    struct DataObject {
        vtbl: *const DataObjectVtbl,
        refs: AtomicU32,
        path: PathBuf,
    }

    static DATA_OBJECT_VTBL: DataObjectVtbl = DataObjectVtbl {
        query_interface: do_query_interface,
        add_ref: do_add_ref,
        release: do_release,
        get_data: do_get_data,
        get_data_here: do_get_data_here,
        query_get_data: do_query_get_data,
        get_canonical_format_etc: do_get_canonical_format_etc,
        set_data: do_set_data,
        enum_format_etc: do_enum_format_etc,
        d_advise: do_d_advise,
        d_unadvise: do_d_unadvise,
        enum_d_advise: do_enum_d_advise,
    };

    unsafe extern "system" fn do_query_interface(
        this: *mut DataObject,
        riid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32 {
        unsafe {
            if ppv.is_null() {
                return E_NOINTERFACE;
            }
            if !riid.is_null() && (*riid == IID_IUNKNOWN || *riid == IID_IDATA_OBJECT) {
                *ppv = this as *mut c_void;
                do_add_ref(this);
                S_OK
            } else {
                *ppv = ptr::null_mut();
                E_NOINTERFACE
            }
        }
    }

    unsafe extern "system" fn do_add_ref(this: *mut DataObject) -> u32 {
        unsafe { (*this).refs.fetch_add(1, Ordering::Relaxed) + 1 }
    }

    unsafe extern "system" fn do_release(this: *mut DataObject) -> u32 {
        unsafe {
            let prev = (*this).refs.fetch_sub(1, Ordering::AcqRel);
            if prev == 1 {
                drop(Box::from_raw(this));
            }
            prev - 1
        }
    }

    fn matches_hdrop(fmt: &FormatEtc) -> bool {
        fmt.cf_format == CF_HDROP
            && fmt.dw_aspect == DVASPECT_CONTENT
            && (fmt.tymed & TYMED_HGLOBAL) != 0
    }

    unsafe fn build_hdrop(path: &Path) -> *mut c_void {
        unsafe {
            let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
            wide.push(0); // end of path
            wide.push(0); // double-null terminator

            let hdr_size = std::mem::size_of::<DropFiles>();
            let list_bytes = wide.len() * std::mem::size_of::<u16>();
            let total = hdr_size + list_bytes;

            let hmem = GlobalAlloc(GMEM_MOVEABLE | GMEM_ZEROINIT, total);
            if hmem.is_null() {
                return ptr::null_mut();
            }
            let raw = GlobalLock(hmem) as *mut u8;
            if raw.is_null() {
                GlobalFree(hmem);
                return ptr::null_mut();
            }
            let header = DropFiles {
                p_files: hdr_size as u32,
                pt_x: 0,
                pt_y: 0,
                f_nc: 0,
                f_wide: 1,
            };
            ptr::write_unaligned(raw as *mut DropFiles, header);
            ptr::copy_nonoverlapping(wide.as_ptr() as *const u8, raw.add(hdr_size), list_bytes);
            GlobalUnlock(hmem);
            hmem
        }
    }

    unsafe extern "system" fn do_get_data(
        this: *mut DataObject,
        pformatetc_in: *const FormatEtc,
        pmedium: *mut StgMedium,
    ) -> i32 {
        unsafe {
            if pformatetc_in.is_null() || pmedium.is_null() {
                return DV_E_FORMATETC;
            }
            let fmt = &*pformatetc_in;
            if fmt.cf_format != CF_HDROP || fmt.dw_aspect != DVASPECT_CONTENT {
                return DV_E_FORMATETC;
            }
            if (fmt.tymed & TYMED_HGLOBAL) == 0 {
                return DV_E_TYMED;
            }
            let hmem = build_hdrop(&(*this).path);
            if hmem.is_null() {
                return E_OUTOFMEMORY;
            }
            (*pmedium).tymed = TYMED_HGLOBAL;
            (*pmedium).h_global = hmem;
            (*pmedium).p_unk_for_release = ptr::null_mut();
            S_OK
        }
    }

    unsafe extern "system" fn do_get_data_here(
        _this: *mut DataObject,
        _pformatetc: *const FormatEtc,
        _pmedium: *mut StgMedium,
    ) -> i32 {
        E_NOTIMPL
    }

    unsafe extern "system" fn do_query_get_data(
        _this: *mut DataObject,
        pformatetc: *const FormatEtc,
    ) -> i32 {
        unsafe {
            if pformatetc.is_null() {
                return DV_E_FORMATETC;
            }
            if matches_hdrop(&*pformatetc) {
                S_OK
            } else {
                DV_E_FORMATETC
            }
        }
    }

    unsafe extern "system" fn do_get_canonical_format_etc(
        _this: *mut DataObject,
        _pformatetc_in: *const FormatEtc,
        pformatetc_out: *mut FormatEtc,
    ) -> i32 {
        unsafe {
            if !pformatetc_out.is_null() {
                (*pformatetc_out).ptd = ptr::null_mut();
            }
            E_NOTIMPL
        }
    }

    unsafe extern "system" fn do_set_data(
        _this: *mut DataObject,
        _pformatetc: *const FormatEtc,
        _pmedium: *mut StgMedium,
        _f_release: i32,
    ) -> i32 {
        E_NOTIMPL
    }

    unsafe extern "system" fn do_enum_format_etc(
        _this: *mut DataObject,
        _dw_direction: u32,
        ppenum_formatetc: *mut *mut c_void,
    ) -> i32 {
        unsafe {
            if !ppenum_formatetc.is_null() {
                *ppenum_formatetc = ptr::null_mut();
            }
            E_NOTIMPL
        }
    }

    unsafe extern "system" fn do_d_advise(
        _this: *mut DataObject,
        _pformatetc: *const FormatEtc,
        _advf: u32,
        _p_adv_sink: *mut c_void,
        pdw_connection: *mut u32,
    ) -> i32 {
        unsafe {
            if !pdw_connection.is_null() {
                *pdw_connection = 0;
            }
            E_NOTIMPL
        }
    }

    unsafe extern "system" fn do_d_unadvise(_this: *mut DataObject, _dw_connection: u32) -> i32 {
        E_NOTIMPL
    }

    unsafe extern "system" fn do_enum_d_advise(
        _this: *mut DataObject,
        ppenum_advise: *mut *mut c_void,
    ) -> i32 {
        unsafe {
            if !ppenum_advise.is_null() {
                *ppenum_advise = ptr::null_mut();
            }
            E_NOTIMPL
        }
    }

    /// Starts a blocking native Windows OLE drag-and-drop operation for `path`.
    /// Returns `true` if a drop completed with `DROPEFFECT_MOVE` (caller should refresh).
    pub fn start_drag_file(path: &Path) -> bool {
        unsafe {
            let hr_init = OleInitialize(ptr::null_mut());
            let data_obj = Box::into_raw(Box::new(DataObject {
                vtbl: &DATA_OBJECT_VTBL,
                refs: AtomicU32::new(1),
                path: path.to_path_buf(),
            }));
            let drop_src = Box::into_raw(Box::new(DropSource {
                vtbl: &DROP_SOURCE_VTBL,
                refs: AtomicU32::new(1),
            }));
            let mut effect: u32 = 0;
            let allowed = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
            let hr = DoDragDrop(
                data_obj as *mut c_void,
                drop_src as *mut c_void,
                allowed,
                &mut effect,
            );
            do_release(data_obj);
            ds_release(drop_src);
            if hr_init >= 0 {
                OleUninitialize();
            }
            hr == DRAGDROP_S_DROP && (effect & DROPEFFECT_MOVE) != 0
        }
    }
}

#[cfg(windows)]
pub use imp::start_drag_file;

#[cfg(not(windows))]
pub fn start_drag_file(_path: &std::path::Path) -> bool {
    false
}
