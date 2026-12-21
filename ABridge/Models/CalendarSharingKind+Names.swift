extension CalendarSharingKind {
    var sharingTitle: String {
        switch self {
        case .reminderLists: "Shared lists"
        case .eventCalendars: "Shared calendars"
        }
    }

    var pluralNoun: String {
        switch self {
        case .reminderLists: "lists"
        case .eventCalendars: "calendars"
        }
    }
}
