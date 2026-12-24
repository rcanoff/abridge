// Fixed Messages JXA. Requests arrive as JSON on stdin. A not_started refusal means no dispatch;
// once dispatch_started, an unconfirmed part may already be with Messages. Never retry it here.
function run(argv) {
  var phase = 'not_started';
  var sent = 0;
  // Set only by this script's own checks, so a Messages error never reads as a verified change.
  var reason;
  try {
    var request = JSON.parse(readRequest());
    // The name "Messages" can resolve to Messages Assistant Extension instead.
    var app = Application('com.apple.MobileSMS');
    var target;
    if (request.chat_guid) {
      target = app.chats.byId(request.chat_guid);
      // Resolve now: a missing chat fails here, before anything is sent.
      target.id();
    } else {
      var wanted = request.service === 'sms' ? 'SMS' : 'iMessage';
      var account = null;
      var accounts = app.accounts();
      for (var i = 0; i < accounts.length; i++) {
        var serviceType;
        try {
          serviceType = accounts[i].serviceType();
        } catch (error) {
          // Messages can fail to describe one account even when the next one works.
          if (error.errorNumber === -10000) continue;
          throw error;
        }
        if (String(serviceType) === wanted && accounts[i].enabled()) {
          account = accounts[i];
          break;
        }
      }
      if (!account) {
        return JSON.stringify({ok: false, phase: 'not_started', number: 0, reason: 'no_account', sent: 0});
      }
      // Messages can resolve a handle directly even when enumerating participants fails.
      target = account.participants.byName(request.to);
    }
    function refuse(code) {
      reason = code;
      throw new Error(code);
    }
    // The local chat snapshot can predate staging. Confirm the live target before each part.
    function checkTarget() {
      if (request.chat_guid && request.expected_handles && target.id() !== request.chat_guid) {
        refuse('target_changed');
      }
      // Present only for an agent limited to selected chats. Null matches no live service.
      if (request.expected_service !== undefined) {
        var live = String(target.account().serviceType()).toLowerCase();
        if (live !== String(request.expected_service).toLowerCase()) {
          refuse('target_changed');
        }
      }
      if (!request.expected_handles) return;
      var people = request.chat_guid ? target.participants() : [target];
      if (!Array.isArray(people)) refuse('target_changed');
      var actual = people.map(function(person) { return person.handle(); });
      var readable = actual.every(function(handle) { return typeof handle === 'string' && handle.trim() !== ''; });
      if (!readable) refuse('target_changed');
      if (JSON.stringify(actual.sort()) !== JSON.stringify(request.expected_handles.sort())) {
        // Only a chat's own list proves a membership change; a bare recipient is the target itself.
        refuse(request.chat_guid ? 'participants_changed' : 'target_changed');
      }
    }
    if (request.text) {
      checkTarget();
      phase = 'dispatch_started';
      app.send(request.text, {to: target});
      sent++;
    }
    for (var j = 0; j < request.files.length; j++) {
      checkTarget();
      phase = 'dispatch_started';
      app.send(Path(request.files[j]), {to: target});
      sent++;
    }
    return JSON.stringify({ok: true, sent: sent});
  } catch (error) {
    var number = (error && typeof error.errorNumber === 'number') ? error.errorNumber : 0;
    return JSON.stringify({ok: false, phase: phase, number: number, sent: sent, reason: reason});
  }
}

function readRequest() {
  ObjC.import('Foundation');
  var data = $.NSFileHandle.fileHandleWithStandardInput.readDataToEndOfFile;
  if (!data || data.isNil() || data.length === 0) {
    throw new Error('empty messages request');
  }
  var text = $.NSString.alloc.initWithDataEncoding(data, $.NSUTF8StringEncoding);
  if (!text || text.isNil()) {
    throw new Error('messages request is not UTF-8');
  }
  return text.js;
}
