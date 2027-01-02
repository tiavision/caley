// sinter helpers: pure functions templates call by name (`eventTimeLabel(ev)`). The page module imports only what
// a page uses. Messages (`m.nav_mail()`) are sinter's own, from messages/{locale}.json (project.inlang); TS code
// imports `m` from '@tiaforge-ui/sinter/messages'. sinter's built-in date(), time(), datetime(), relative(),
// number() and bytes() need no export here; they format with $locale, the language sinter picked.
// Add a page's formatting helpers here (or re-export them from a module next to the page); keep them pure.

// pagePath('/calendar/'): a page URL in this page's language, for navigate() (the build localizes only the links in the markup)
export { pagePath } from './lib/locale-path.ts';

export {
  partstatKey,
  localDateIso,
  eventTimeLabel,
  formatEventTime,
  formatEventTimes,
  formatRecurrence,
  formatAlarm,
} from './lib/format.ts';

// the notices at the top of the pages (src/components/app-notices.html)
export { noticeWhat, noticeWhy, noticeTried, noticeFix, noticeHoldsMail, noticeRetries } from './lib/notices.ts';

export { contactShare, eventShare } from './lib/share.ts';

// the search over everything (find/index.html)
export { findWords, findIn, findHref, findGroups, findStep } from './lib/find.ts';

// files dragged onto the page from the desktop (compose, the calendar)
export { hasFiles, inEditor, droppedFiles, pastedFiles, droppedIcs } from './lib/dropped-files.ts';

// the words of sinter-alloy's components (their `text` prop)
export { rangeText, sortableText, dayText, comboboxText } from './lib/alloy-text.ts';
// sinter-alloy's helpers over a sortable's or a board's `move` (the order a save sends, the optimistic sort value)
export * as alloy from '@tiavision/sinter-alloy';

export {
  addressbookKey,
  sameContact,
  filterContacts,
  contactKey,
  contactParam,
  addressbookName,
  contactInitial,
  contactSeed,
  nameSeed,
  nameInitial,
  contactPhotoUrl,
  addressQuery,
  addressLines,
  mailtoHref,
  telHref,
  newDraft,
  editDraft,
  draftBody,
  entryDraft,
  emptyAddress,
  addressbooksLabel,
  noContact,
} from './lib/contacts.ts';

// A contact's page (src/components/contact-page.html), and the mail reader's and tasks' ways to it.
export {
  contactEmails, contactOfEmail, wantedDraft, senderContact, taskContact, tasksOfContact, contactTaskDraft, contactEventWhen, isFrom, leavesContact,
  peopleOf, companyOf, orgSuggestions, personDraft, companyDraft, renameNote, touchDays, contactGroups,
} from './lib/contact-page.ts';

export { geoUrl } from './actions/maps.ts';

// Event components (src/components/event-detail.html, event-form.html), search and calendar pages.
export {
  calendarKey,
  eventKey,
  calendarName,
  partstatTone,
  partstatLabel,
  attendeeLabel,
  eventDateLong,
  weekdays,
  newEventDraft,
  editEventDraft,
  occurrenceStart,
  occurrenceTz,
  todayIso,
  newAlarm,
  newAttendee,
  halfHourAfter,
  withStartTime,
  withAllDay,
  chipKey,
  chipByKey,
  shiftIso,
  daysBetween,
  endsBeforeStart,
  eventFormBody,
  eventByKey,
  eventDay,
  eventParam,
  eventHref,
  eventParamDay,
  eventByParam,
  isOpenEvent,
  movedEventBody,
  intervalUnit,
  calendarGroups,
  eventCalendars,
  summarySuggestions,
  applySummarySuggestion,
  attendeeSuggestions,
  sameEvent,
  calendarsLabel,
  newCalendarDraft,
  newCalendarBody,
} from './lib/events.ts';
// The guests of the user's own events (src/components/event-form.html, event-detail.html).
export { guestsNote, asksGuests, asksIdentity, invitesAs, knownToGuests, inviteBody, savedDraft, movedDraft, inviteError, deleteEventError, deleteLabel } from './lib/guests.ts';

// Thread dialog (src/components/thread-dialog.html).
export { threadRows } from './lib/thread.ts';

// ICS import dialog (src/components/import-dialog.html).
export { calendarValue, importEventDate, importDraft, importSummary } from './lib/import.ts';

// Settings page: the CalDAV account dialog, calendar toggles, encryption tab errors.
export { caldavDraft, caldavBody, caldavPasswordAgain, caldavSaveError, withCalendarActive, withCalendarReadOnly, keyImportError, enrollErrorText, recoveryDate } from './lib/settings.ts';
// File storages (WebDAV) and files sent as links: the settings, compose, <storage-files>, <file-link>.
export {
  storageDraft, storagePasswordNeeded, storageBody, storageSaveError, storageError, storagePick, storageCrumbs, entriesMatching, toggledEntry, entryNote,
  filesLarge, filesTooLarge, filesTooLargeText, filesForLinks, withoutFiles, noLinkWork, linksWanted, linkUploaded, linkDay, withoutLink, withLinkChanged, linkDraft, linkDays, linkBody,
} from './lib/storage.ts';
// Errors of calls that may load openpgp: "reload the page" for a stale one (encryption tab, mail reader, compose).
export { loadErrorOr } from './lib/errors.ts';
// Public keys before they are trusted (src/components/pgp-key-facts.html, the settings' key list, the reader, compose).
export { fingerprintText, keyState, keyStateLabel, keyChanges, signerName, signatureLabel, signaturesTitle } from './lib/pgp-keys.ts';

// Mail bodies (src/components/email-reader.html, email-compose.html): sinter-mail's email.parse turns an HTML body into
// the tree <mail-body> renders (no iframe, nothing to sanitize; built by its script builder).
export * as email from '@tiavision/sinter-mail';
// whether a parsed body brings its own page layout (the reader shows it edge to edge)
export { forgottenIn } from './lib/mail-forgotten.ts';
export { keepAfter, worthKeeping, keepRefused, withDraftId, noKeeping, keepStarts, keepEnds, keepSays, keptLate, keepCloses, keptHere, waitsToReturn, draftAgain, closeRefused, leavingRefused, isTyped } from './lib/mail-drafts.ts';
export { movedMail, noToasts, withMoved, withHeld, withKept, withDropped, withoutToast, toastEnds, toastUndone, toastMs, toastElapsed, undoneByKey, unsentMail, draftBack } from './lib/mail-undo.ts';
export { ownLayout } from './lib/mail-html.ts';

// An invitation in the mail shown (src/components/email-invitation.html).
export {
  invitationFile, invitationOf, invitationTitle, invitationState, invitationWarnings, invitationGuests, invitationClashes, invitationCalendar, invitationAnswers, invitationError,
  canAnswer, canRemove, asksCalendar, isAnswer, guestReplyOf, replyTitle, replyState,
} from './lib/invitations.ts';

// The mail list's rows: mails and conversations.
export { mailRows, unfolding, folding, rowShows, rowMarked, tabRow, neighbor, rowClick, allMarked, dragOf, pageSpan, changesList } from './lib/mail-rows.ts';

// Mail pages (mail/index.html, mail/view/index.html, src/components/mail-*.html).
export {
  currentView, folderView, mailboxView, sameView, folderName, viewTitle, badgeCount, mailboxKey, sidebarSections, sidebarOrder, mailTitle,
  toggled, refOf, isRef, urlRef, filterActive, canArchive, moveTargets, bulkOf,
  answeredAs, withFlag, flagBody, moveBody, bulkFlagsBody, bulkMoveBody, bulkBody, inTrash, emptyTrashDays, validTrashDays,
  junkMailbox, inJunk, isDraft, spamBody,
  isSentMailbox, messageDateTime, shownAttachments, attachmentUrl, rawMessageUrl, emlFilename, saveKeys, attachmentCount, pgpBadgeLabel, isIconBadge,
  bodyOrigins, bodyImages, partOptions, viewOrigins, replyOf, shownMessages, matching, composeDraft, composeTitle, recipientToken, withRecipient, contactAddresses,
  recipientHits, senderHits, senderLabel, canSign, canEncrypt, signs, waitingKeys, missingKeys, encryptLabel, vaultUnlockNeeded, unvouchedNote, replyDraft, originalInText, signatureOf, signatureInText, forwardDraft, newAccount, editAccount, discovered, accountBody, accountUi, needsPassword, passwordAgain, secretAgain, accountSaveError, signsInAtServer, jmapRedirectUri,
  identityBody, folderDraft, folderBody, subscribed, canPreviewAttachment, folderKind, htmlAddsValue,
  isIcsAttachment, formatDate, humanSize, textSegments, messageKey, senderName, bareMailbox,
  // page state (src/lib/mail.ts "Page state") and the keys without a control of their own
  bodyOf, readerOn, noReader, inMailbox, noSelection, unmarked, cleared, selecting, bulkBack, openedAt, opensRow, afterBulk,
  noSearch, searchActive, addableSender, senderAdded, listStatus, noView, noDrag, canDrop, mailboxOfKey, markedRead, sharedDraft,
  pageKey, sendsNow, sendKeys, readerKey, listStep, readerScroller, scrollTopFor, siblingRow,
  // the page's URL (src/lib/mail.ts "The mail page's URL")
  urlView, shownView, viewHref, urlLags, noSearchBox, mailSearch,
} from './lib/mail.ts';

// What the reader warns of (src/components/email-reader.html, email-link-check.html, email-account.html): links whose
// text is not where they go, the sender, a Reply-To elsewhere, risky attachments, the account's authserv-ids.
export {
  linkFacts, promptedLink, linkPrompts, linkKey, replyToNote, senderHints, authDetail, fileRiskText, hasAuthserv, toggledAuthserv,
} from './lib/mail-checks.ts';

// Calendar page.
export { userTz } from './lib/date-format.ts';
export {
  addDays, mondayOf, monthOf, weekMonth, weekPickerDay, addMonths, weekRangeText, dayLabel, dayCollapsed, eventsOn, weekMove,
  weekPositions, weekColumnDate, farStep, inWeek, monthGridHeader, dayMarks, monthTitle,
  cellEvents, swipeStep, monthLabel, monthCells, monthRange, monthEnd, nearMonths, shownDays, hasGrid, stepTo, weekDates, hasDay,
} from './lib/calendar.ts';
export { threadOfEmail } from './lib/thread.ts';
// Tasks on the calendar page (calendar/index.html, src/components/calendar-task.html).
export {
  taskRange, tasksOn, taskTime, taskLate, taskListKey, taskStatusBody, taskDone, taskCheckLabel, cellItems,
  taskDragKey, taskByDragKey, movedTaskBody,
} from './lib/calendar-tasks.ts';

// Focus and scroll targets for handlers (typed, no casts).
export { elementIn } from './lib/dom.ts';

// Tasks page (tasks/index.html, src/components/task-*.html).
export {
  listKey, taskLists, writableLists, shownList, smartOf, realListOf, listByKey, taskView, withView, tasksHref, withCompleted, listTitle, listCounts,
  isOpen, isDone, dateOf, priorityMark, priorityLevel, hasRing, byOrder, openRoots, doneRoots, subtasksOf, treeOf, depthOf,
  subtaskText, hasSubtasks, taskGroups, groupRoots, dueText, dueState, repeatsText, completedText, boardColumns, boardStatus, boardText,
  repeatChoice, reminderHint, newTaskDraft, editTaskDraft, taskBody, formLists, parentChoices, quickBody, newListDraft, newListBody,
  editListDraft, editListBody, dueLabel, pickerName,
} from './lib/tasks.ts';
// Tasks made from a mail (src/components/email-reader.html, mail/index.html's ?mid=).
export { mailFormats, noMailTemplate, mailTemplateName } from './lib/mail-text.ts';
export { mailPictureSizes, picturesIn, withoutPicture } from './lib/mail-pictures.ts';
export { mailMid, mailLink, pageOrigin, makeTaskBlocked, mailTaskDraft, tasksOfMail, locatedHref } from './lib/mail-tasks.ts';

// Notes of tasks and descriptions of events (<note-text>, <note-editor>, the search results).
export { noteFormats, noteEntries, noteLine } from './lib/note-plain.ts';
// "Link to…" in them (<note-link>)
export { noteLink, noteLast, noteGroups, noteLeads, hasGuests } from './lib/note-links.ts';

export { pageMark } from './lib/page-icons.ts';
export { pageTitle } from './lib/page-title.ts';
// Wiki page (wiki/, src/components/wiki-*.html); sinter-markdown's md.parse for the editor's preview and old versions.
export {
  wikiHref,
  wikiTitle,
  wikiStages, wikiStage, wikiStageName, wikiBoardHref, wikiAbove,
  wikiChildren,
  wikiNode,
  wikiSubtree,
  wikiTrashedBelow,
  wikiTrashedWhen,
  wikiFlipped,
  wikiOpen,
  wikiParents,
  wikiTemplates,
  wikiTemplatesPage,
  wikiAmongTemplates,
  wikiPlaces,
  wikiMovePlan,
  wikiLastIn,
  wikiReorder,
  wikiDropRefused,
  wikiPathAfter,
  wikiLeaves,
  newWikiDraft,
  renameWikiDraft,
  wikiLinkHref,
  wikiLinkOut,
  wikiTasks,
  wikiTicked,
  wikiSteady,
  wikiHasCode,
  wikiIsDiagram,
  wikiImage,
  wikiImageLinked,
  wikiImageShown,
  wikiIsFormula,
  wikiIsInlineFormula,
  wikiFormulas,
  wikiTickAdded,
  wikiTickDone,
  wikiPageLink,
  wikiFileInsert, wikiImageSize, wikiImageSizes,
  wikiUploadError,
  wikiMatches,
  wikiSpace, wikiSpaces, wikiSpaceIn, wikiSpaceId, wikiShut, wikiMayWrite, wikiAt, wikiSealed, sealedFileUrl, wikiLockText, wikiPeopleWork, wikiAfterPeople,
  wikiSpaceName,
  wikiRoles,
  wikiPeopleError,
  wikiNames,
  wikiPublicUrl,
  wikiExportUrl,
  wikiImportCounts, wikiImportOf,
  wikiImportError,
  wikiPublicLink,
  rtKey, wikiCodeLanguages,
  wikiEditorText, wikiMark, wikiCompared, wikiDidDays, wikiDidNames, wikiDidWhat, wikiDidsHref,
} from './lib/wiki.ts';
export { wikiFileLink, wikiUploadHint } from './lib/wiki-files.ts';
// The wiki and the rest of Caley: links to mails, events, contacts and tasks, pages made from a mail or an event.
export {
  taskPageHref, tasksOfPage, pageTaskDraft,
  wikiLinkKind, wikiLead, wikiSearches, wikiFinds, contactShown, mailNote, eventNote, contactNote, noteHeading, noteBody, noteFiles, noteForm, noteFlipped, notePages, noteSpaces, noteSpace, noteParent, noteTemplate, wikiEditHref,
} from './lib/wiki-links.ts';
// code's colours, loaded with refractor when a text has code (a let that calls it is undefined until then)
export * as code from './lib/code-colors.ts';
export * as md from '@tiaforge-ui/sinter-markdown';
// AI agents (connect/, the settings page's tab, src/components/agent-access.html).
export { noAccess, reachesNothing, accessAreas, withAll, withRead, withAdd, withContacts, withEverything, readsEverything, readsMail, mailPeriods, accessLines, agentDid, agentDidAt, agentAskError, agentUsed, agentAddress, agentWikiLevel, agentWikiLevels, agentWikiWarning, agentWikiError } from './lib/agents.ts';
