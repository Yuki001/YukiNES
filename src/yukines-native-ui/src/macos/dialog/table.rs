//! NSTableView requests only visible rows, including large cheat searches.
use super::{mtm, ns, Events};
use crate::DialogValue;
use objc2::{
    define_class, msg_send, rc::Retained, runtime::ProtocolObject, sel, DefinedClass,
    MainThreadOnly,
};
use objc2_app_kit::*;
use objc2_foundation::{NSIndexSet, NSNotification, NSObject, NSObjectProtocol, NSRect};
use std::{cell::RefCell, rc::Rc};

struct Rows {
    events: Rc<Events>,
    id: u16,
    items: RefCell<Vec<String>>,
}

define_class!(
    #[unsafe(super = NSObject)]
    #[name = "YukiNESTableSource"]
    #[thread_kind = MainThreadOnly]
    #[ivars = Rows]
    struct TableSource;
    unsafe impl NSObjectProtocol for TableSource {}
    unsafe impl NSControlTextEditingDelegate for TableSource {}
    unsafe impl NSTableViewDataSource for TableSource {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn count(&self, _table: &NSTableView) -> isize {
            self.ivars().items.borrow().len() as isize
        }
    }
    unsafe impl NSTableViewDelegate for TableSource {
        #[unsafe(method_id(tableView:viewForTableColumn:row:))]
        fn cell(
            &self,
            _table: &NSTableView,
            column: Option<&NSTableColumn>,
            row: isize,
        ) -> Option<Retained<NSView>> {
            self.label(column, row)
        }

        #[unsafe(method(tableViewSelectionDidChange:))]
        fn selected(&self, note: &NSNotification) {
            let Some(table) = note.object().and_then(|t| t.downcast::<NSTableView>().ok()) else {
                return;
            };
            if let Ok(index) = usize::try_from(table.selectedRow()) {
                self.ivars()
                    .events
                    .value(self.ivars().id, DialogValue::Index(index));
            }
        }
    }
    impl TableSource {
        #[unsafe(method(yukiDoubleClick:))]
        fn double(&self, table: &NSTableView) {
            if table.clickedRow() >= 0 {
                self.ivars().events.clicked(self.ivars().id);
            }
        }
    }
);

pub(super) struct Table {
    pub view: Retained<NSTableView>,
    source: Retained<TableSource>,
}

impl Table {
    pub fn new(
        bounds: NSRect,
        id: u16,
        events: &Rc<Events>,
        columns: &[(String, i32)],
        items: &[String],
        selected: usize,
    ) -> Self {
        let this = TableSource::alloc(mtm()).set_ivars(Rows {
            events: events.clone(),
            id,
            items: RefCell::default(),
        });
        let source: Retained<TableSource> = unsafe { msg_send![super(this), init] };
        let view = NSTableView::initWithFrame(NSTableView::alloc(mtm()), bounds);
        view.setUsesAlternatingRowBackgroundColors(true);
        view.setAllowsMultipleSelection(false);
        view.setAllowsColumnReordering(false);
        view.setRowHeight(20.);
        let single = [(String::new(), (bounds.size.width - 20.).max(1.) as i32)];
        let columns = if columns.is_empty() {
            view.setHeaderView(None);
            &single[..]
        } else {
            columns
        };
        for (index, (title, width)) in columns.iter().enumerate() {
            let col = NSTableColumn::initWithIdentifier(
                NSTableColumn::alloc(mtm()),
                &ns(&index.to_string()),
            );
            col.setTitle(&ns(title));
            col.setWidth((*width).into());
            col.setEditable(false);
            view.addTableColumn(&col);
        }
        unsafe {
            view.setDataSource(Some(ProtocolObject::from_ref(&*source)));
            view.setDelegate(Some(ProtocolObject::from_ref(&*source)));
            view.setTarget(Some(&source));
            view.setDoubleAction(Some(sel!(yukiDoubleClick:)));
        }
        let this = Self { view, source };
        this.reload(items, selected);
        this
    }
    pub fn reload(&self, items: &[String], selected: usize) {
        self.source.ivars().items.replace(items.to_vec());
        self.view.reloadData();
        self.select(selected);
    }
    pub fn select(&self, index: usize) {
        if index < self.source.ivars().items.borrow().len()
            && self.view.selectedRow() != index as isize
        {
            self.view.selectRowIndexes_byExtendingSelection(
                &NSIndexSet::indexSetWithIndex(index),
                false,
            );
            self.view.scrollRowToVisible(index as isize);
        }
    }
}

impl Drop for Table {
    fn drop(&mut self) {
        unsafe {
            self.view.setDelegate(None);
            self.view.setDataSource(None);
            self.view.setTarget(None);
        }
    }
}

impl TableSource {
    fn label(&self, column: Option<&NSTableColumn>, row: isize) -> Option<Retained<NSView>> {
        let col = column?.identifier().to_string().parse().ok()?;
        let items = self.ivars().items.borrow();
        let text = items
            .get(row as usize)?
            .split('\t')
            .nth(col)
            .unwrap_or_default();
        let label = NSTextField::labelWithString(&ns(text), mtm());
        label.setFont(Some(&NSFont::systemFontOfSize(12.)));
        label.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
        label.setToolTip(Some(&ns(text)));
        Some(label.into_super().into_super())
    }
}
