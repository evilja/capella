export type EndpointAuth =
  | 'none' | 'public' | 'token' | 'xsrf' | 'optional-session' | 'session'
  | 'role' | 'gateway' | 'optional-user' | 'user' | 'external'

export type RequestEncoding =
  | 'none' | 'query' | 'json' | 'form' | 'multipart' | 'binary' | 'dynamic'
export type ResponseHint = 'auto' | 'json' | 'text' | 'binary' | 'stream'

export interface EndpointSpec {
  key: string
  method: string
  path: string
  auth: EndpointAuth
  request: RequestEncoding
  response: ResponseHint
  description: string
}

export interface UploadFile {
  fieldName: string
  fileName: string
  contentType?: string
  /** Standard Base64 file content. */
  dataBase64: string
}

export interface EndpointOptions {
  pathParams?: Record<string, string>
  query?: Record<string, string | number | boolean | Array<string | number | boolean> | null>
  body?: unknown
  form?: Record<string, string | number | boolean | Array<string | number | boolean> | null>
  files?: UploadFile[]
  bodyBase64?: string
  contentType?: string
  headers?: Record<string, string>
  auth?: EndpointAuth
  referer?: string
  response?: ResponseHint
  timeoutMs?: number
  allowStatus?: number[]
}

export interface RealtimeEvent {
  transport: 'websocket' | 'socket-io' | 'sse'
  event?: string
  data: unknown
  id?: string
}

export class RealtimeConnection {
  readonly transport: 'websocket' | 'socket-io' | 'sse'
  /** JSON-encoded RealtimeEvent, or undefined on timeout/close. */
  next(timeoutMs?: number): Promise<string | undefined>
  /** argsJson is a positional JSON array, or one JSON value. */
  emit(event: string, argsJson?: string): Promise<void>
  sendJson(valueJson: string): Promise<void>
  sendText(text: string): Promise<void>
  sendBinaryBase64(dataBase64: string): Promise<void>
  close(): Promise<void>
}

export interface Anime {
  id?: string
  slug: string
  malId?: number
  english?: string
  turkish?: string
  japanese?: string
  romaji?: string
  mediaType?: string
  numberOfEpisodes?: number
  rawJson: string
}

export interface AnimeSearchResult {
  id?: string
  slug: string
  english?: string
  turkish?: string
  romaji?: string
}

export interface Fansub {
  id?: string
  name: string
  secureName?: string
  avatar?: string
  banner?: string
  rawJson: string
}

export interface FansubUpdate {
  name?: string
  about?: string
  website?: string
  discord?: string
}

export interface EpisodeSource {
  fansubSecureName: string
  contributors?: string
  playerNumber: number
  url: string
  /** JSON object containing adapter-specific fields. */
  extraJson?: string
}

export interface PublishedEpisode {
  anime: Anime
  responseJson?: string
}

export interface AnimeciXSearchHit {
  acixId: number
  malId?: number
  tmdbId?: number
  name: string
  rawJson: string
}

export interface AnimeciXTranslatorTemplate {
  id: number
  mongoId?: string
  name: string
  translator: string
  translatorUrl?: string
  discord?: string
  isGeneral?: boolean
  rawJson: string
  displayName: string
}

export interface AnimeciXApiResponse {
  status: number
  bodyJson: string
}

export interface AnimeciXTmdbImportResult {
  status: number
  acixId?: number
  bodyJson: string
}

export interface AnimeciXVideoTitle {
  name: string
  poster?: string
}

export interface AnimeciXVideoPayload {
  name?: string
  extra: string
  thumbnail?: string
  url: string
  template: number
  titleId: number
  seasonNum?: number
  episodeNum?: number
  quality?: string
  language?: string
  category?: string
  order?: number
  machineTranslate?: boolean
  hardcode?: boolean
  title?: AnimeciXVideoTitle
}

export class AnimeciXClient {
  /** Pass an empty token for public/session-only use. Credentials are paired. */
  constructor(bearerToken: string, email?: string, password?: string)
  authenticate(): Promise<void>
  endpoints(): EndpointSpec[]
  /** Returns a JSON-encoded EndpointResponse. */
  request(endpoint: string, optionsJson?: string): Promise<string>
  liveGateway(): Promise<RealtimeConnection>
  joinLive(eventId: string, translatorId: string): Promise<RealtimeConnection>
  search(query: string, limit?: number): Promise<AnimeciXSearchHit[]>
  resolveMalId(query: string, malId: number): Promise<AnimeciXSearchHit | undefined>
  translators(): Promise<AnimeciXTranslatorTemplate[]>
  importTmdb(tmdbId: string, mediaType: 'series' | 'movies'): Promise<AnimeciXTmdbImportResult>
  publishMultishare(payload: AnimeciXVideoPayload): Promise<AnimeciXApiResponse>
  publishMultiple(payload: AnimeciXVideoPayload, links: string[]): Promise<AnimeciXApiResponse>
}

export interface AnizmAnimeSearchResult {
  infoId: number
  title: string
  originalTitle?: string
  englishTitle?: string
  otherNames?: string
  slug: string
  poster?: string
  year?: string
  malPoint?: number
  rawJson: string
}

export interface AnizmSearchPage {
  data: AnizmAnimeSearchResult[]
  hasMore: boolean
}

export interface AnizmSelectOption {
  id: number
  label: string
}

export interface AnizmPublishingCatalog {
  anime: AnizmSelectOption[]
  fansubs: AnizmSelectOption[]
}

export interface AnizmImportAnimeResult {
  created: boolean
  existingInfoId?: number
  existingTitle?: string
  response: string
}

export interface AnizmMutationResponse {
  status: number
  body: string
}

export interface AnizmEpisodeCreate {
  animeId: number
  number: string
  episodeType: 'Normal' | 'Special' | 'OVA' | 'Movie' | 'Fragman'
  hidden: boolean
  titleSuffix: string
  translator: string
  encoder: string
  fansubId: number
  bluray: boolean
}

export interface AnizmTranslationCreate {
  animeId: number
  episodeId: number
  translator: string
  fansubId: number
  encoder: string
  bluray: boolean
}

export interface AnizmVideoCreate {
  animeId: number
  episodeId: number
  translationId: number
  /** Absolute player URL or iframe markup. */
  embed: string
  uploaderIdentifier?: string
}

export class AnizmClient {
  /** Omit credentials for public catalog routes. */
  constructor(email?: string, password?: string)
  authenticate(): Promise<void>
  endpoints(): EndpointSpec[]
  /** Returns a JSON-encoded EndpointResponse. */
  request(endpoint: string, optionsJson?: string): Promise<string>
  search(query: string, page?: number): Promise<AnizmSearchPage>
  publishingCatalog(): Promise<AnizmPublishingCatalog>
  episodesForAnime(animeId: number): Promise<AnizmSelectOption[]>
  translationRelations(animeId: number, episodeId: number): Promise<AnizmSelectOption[]>
  importAnime(malId: number, turkishSummary: string): Promise<AnizmImportAnimeResult>
  addEpisode(request: AnizmEpisodeCreate): Promise<AnizmMutationResponse>
  addTranslation(request: AnizmTranslationCreate): Promise<AnizmMutationResponse>
  addVideo(request: AnizmVideoCreate): Promise<AnizmMutationResponse>
}

export class OpenAnimeClient {
  /** Omit both parameters for an anonymous catalog-only client. */
  constructor(email?: string, password?: string)
  authenticate(): Promise<void>
  endpoints(): EndpointSpec[]
  /** Returns a JSON-encoded EndpointResponse. */
  request(endpoint: string, optionsJson?: string): Promise<string>
  streamEndpoint(endpoint: string, optionsJson?: string): Promise<RealtimeConnection>
  latestEpisodeGateway(): Promise<RealtimeConnection>
  watchTogether(): Promise<RealtimeConnection>
  createWatchTogether(animeJson: string, timestamp: number): Promise<RealtimeConnection>
  joinWatchTogether(
    roomCode: string,
    password: string | undefined,
    animeJson: string,
    timestamp: number,
  ): Promise<RealtimeConnection>
  notificationStream(): Promise<RealtimeConnection>
  aiSearchStream(query: string, mode: string, challengeToken?: string): Promise<RealtimeConnection>
  search(query: string): Promise<AnimeSearchResult[]>
  anime(slug: string): Promise<Anime>
  publicFansubs(): Promise<Fansub[]>
  availableFansubs(): Promise<Fansub[]>
  /** Raw OpenAnime user JSON. */
  currentUser(): Promise<string>
  fansub(idOrSecureName: string): Promise<Fansub>
  createFansub(name: string): Promise<string | undefined>
  updateFansub(idOrSecureName: string, update: FansubUpdate): Promise<string | undefined>
  /** Raw OpenAnime members JSON. */
  fansubMembers(fansubId: string): Promise<string>
  addFansubMember(fansubId: string, usernameOrUserId: string): Promise<string | undefined>
  updateFansubMemberRole(fansubId: string, userId: string, role: string): Promise<string | undefined>
  removeFansubMember(fansubId: string, userId: string): Promise<string | undefined>
  /** Raw OpenAnime season JSON. */
  season(slug: string, season: number): Promise<string>
  /** Raw OpenAnime episode JSON. */
  episode(slug: string, season: number, episode: number, fansubId?: string): Promise<string>
  resolveMalId(malId: number, title?: string): Promise<Anime>
  publishEpisode(
    slug: string,
    season: number,
    episode: number,
    source: EpisodeSource,
  ): Promise<string | undefined>
  deleteEpisodeSource(
    slug: string,
    season: number,
    episode: number,
    fansubSecureName: string,
    resolution?: number,
  ): Promise<string | undefined>
  uploadAssSubtitle(
    slug: string,
    season: number,
    episode: number,
    fansubSecureName: string,
    content: string,
    contributors?: string,
  ): Promise<string | undefined>
  /** Raw processed subtitle JSON. */
  assSubtitle(
    slug: string,
    season: number,
    episode: number,
    fansubSecureName: string,
  ): Promise<string>
  publishEpisodeByMalId(
    malId: number,
    title: string | undefined,
    season: number,
    episode: number,
    source: EpisodeSource,
  ): Promise<PublishedEpisode>
}

export function gatewayToken(sessionId: string): string
export function detectPlayerProvider(url: string): number | undefined
