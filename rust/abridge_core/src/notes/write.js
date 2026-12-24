// Fixed Notes JXA. Requests arrive as JSON on stdin.
function run(argv) {
  var request = JSON.parse(readRequest(argv));
  var app = Application('Notes');
  var id;
  if (request.action === 'create_note') {
    var folder = app.folders.byId(request.folder_id);
    requireDestination(request, folder);
    var created = app.make({new: 'note', withProperties: {body: request.body}, at: folder});
    id = created.id();
  } else if (request.action === 'update_note') {
    var note = app.notes.byId(request.note_id);
    requireSource(request, note);
    var live = note.modificationDate();
    var liveMs = (live && live.getTime) ? live.getTime() : NaN;
    // A couple of seconds covers Notes' date resolution. A newer live note, or a different
    // attachment count, means someone edited it after the snapshot. Refuse before writing.
    if (typeof request.modification_ms !== 'number' || !(liveMs <= request.modification_ms + 2000)) {
      throw new Error(request.note_changed_error);
    }
    if (elementCount(note.attachments) !== request.attachment_count) {
      throw new Error(request.note_changed_error);
    }
    requireSource(request, note);
    note.body = request.body;
    id = note.id();
  } else if (request.action === 'move_note') {
    var moving = app.notes.byId(request.note_id);
    requireSource(request, moving);
    var destination = app.folders.byId(request.folder_id);
    requireDestination(request, destination);
    requireSource(request, moving);
    app.move(moving, {to: destination});
    id = moving.id();
  } else if (request.action === 'delete_note') {
    var deleting = app.notes.byId(request.note_id);
    // Checked here, at the moment of deletion: a note already in Recently Deleted would be
    // erased for good, whoever moved it there since the caller last read the store.
    if (request.trash_folder_ids.indexOf(deleting.container().id()) !== -1) {
      throw new Error(request.in_trash_error);
    }
    app.delete(deleting);
    // Notes defers saving a scripted delete. Moving the note onto the folder it now sits in
    // (Recently Deleted) changes nothing and runs Notes' move path, which saves at once.
    try { app.move(deleting, {to: deleting.container()}); } catch (error) {}
    id = deleting.id();
  } else if (request.action === 'create_folder') {
    var made;
    if (request.parent_id) {
      var parent = app.folders.byId(request.parent_id);
      made = app.make({new: 'folder', withProperties: {name: request.name}, at: parent});
    } else {
      var account = app.accounts.byId(request.account_id);
      made = app.make({new: 'folder', withProperties: {name: request.name}, at: account});
    }
    id = made.id();
  } else if (request.action === 'delete_folder') {
    // An empty-folder delete stays in memory until Notes saves. save() is that path.
    // -1728 / "Can't get object" means Notes already dropped the folder and has not saved.
    var alreadyGone = false;
    try {
      var folder = app.folders.byId(request.folder_id);
      if (elementCount(folder.notes) > 0 || elementCount(folder.folders) > 0) {
        throw new Error(request.folder_not_empty_error);
      }
      app.delete(folder);
    } catch (error) {
      var text = String(error);
      if (request.folder_not_empty_error && text.indexOf(request.folder_not_empty_error) !== -1) {
        throw error;
      }
      if (text.indexOf('-1728') === -1 && text.indexOf('Can\'t get object') === -1) {
        throw error;
      }
      alreadyGone = true;
    }
    try { app.save(); } catch (error) {}
    return JSON.stringify({id: request.folder_id, gone: true, already_gone: alreadyGone});
  } else {
    throw new Error('unknown notes action');
  }
  return JSON.stringify({id: id});
}

// expected_folder_id is set only when the caller may write in some folders and not others.
// Checked before any other read of the note, and again right before the write.
function requireSource(request, note) {
  if (request.expected_folder_id === undefined) return;
  if (note.id() !== request.note_id || note.container().id() !== request.expected_folder_id) {
    throw new Error(request.note_changed_error);
  }
}

// id() asks Notes for the folder now, so a missing destination fails here, before the write.
function requireDestination(request, folder) {
  if (request.expected_folder_id !== undefined && folder.id() !== request.folder_id) {
    throw new Error(request.note_changed_error);
  }
}

function readRequest(argv) {
  if (argv !== undefined && argv.length > 0 && argv[0]) {
    return argv[0];
  }
  ObjC.import('Foundation');
  var data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  if (!data || data.isNil() || data.length === 0) {
    throw new Error('empty notes request');
  }
  var text = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding);
  if (!text || text.isNil()) {
    throw new Error('notes request is not UTF-8');
  }
  return text.js;
}

function elementCount(elements) {
  var items = elements();
  if (typeof items.length !== 'number') {
    throw new Error('missing notes collection');
  }
  return items.length;
}
