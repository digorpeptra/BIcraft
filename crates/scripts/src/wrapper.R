# BIcraft's wrapper around an R script of R.Execute (docs/formats/scripts.md).
# Run as `Rscript wrapper.R FOLDER`: it reads the input tables FOLDER/inputs.csv lists as data
# frames, runs FOLDER/script.R with them as variables, then writes every data frame the script
# leaves to FOLDER/out (frames.csv and one CSV file per frame). Base R only.
local({
  folder <- commandArgs(trailingOnly = TRUE)[[1]]

  rows <- function(path) {
    if (file.info(path)$size == 0) return(NULL)
    utils::read.csv(path, header = FALSE, colClasses = "character", na.strings = character(0),
                    quote = "\"", comment.char = "", check.names = FALSE, encoding = "UTF-8",
                    stringsAsFactors = FALSE, blank.lines.skip = FALSE)
  }

  column <- function(x, kind) {
    some <- x != ""
    if (kind == "text") {
      y <- substring(x, 2)
      y[!some] <- NA
    } else if (kind == "int" || kind == "float") {
      y <- rep(NA_real_, length(x))
      y[some] <- as.numeric(x[some])
    } else if (kind == "logical") {
      y <- x == "1"
      y[!some] <- NA
    } else if (kind == "date") {
      y <- as.Date(rep(NA_character_, length(x)))
      y[some] <- as.Date(x[some], format = "%Y-%m-%d")
    } else if (kind == "datetime" || kind == "datetimezone") {
      y <- as.POSIXct(rep(NA_character_, length(x)), tz = "UTC")
      y[some] <- as.POSIXct(sub("+00:00", "", x[some], fixed = TRUE), format = "%Y-%m-%dT%H:%M:%OS", tz = "UTC")
    } else {
      y <- x
      y[!some] <- NA
    }
    y
  }

  read <- function(path) {
    raw <- rows(path)
    body <- raw[-(1:2), , drop = FALSE]
    cols <- lapply(seq_along(raw), function(i) column(body[[i]], raw[[i]][[2]]))
    names(cols) <- vapply(seq_along(raw), function(i) raw[[i]][[1]], character(1))
    as.data.frame(cols, check.names = FALSE, stringsAsFactors = FALSE)
  }

  cell <- function(x) {
    if (is.factor(x)) x <- as.character(x)
    if (inherits(x, "Date")) {
      kind <- "date"; v <- format(x, "%Y-%m-%d")
    } else if (inherits(x, "POSIXt")) {
      kind <- "datetime"
      # half a microsecond more: R cuts the digits of a double, it does not round them
      v <- format(as.POSIXct(x) + 5e-7, "%Y-%m-%dT%H:%M:%OS6", tz = "UTC")
    } else if (is.logical(x)) {
      kind <- "logical"; v <- ifelse(x, "1", "0")
    } else if (is.integer(x)) {
      kind <- "int"; v <- as.character(x)
    } else if (is.numeric(x)) {
      kind <- "float"; v <- sprintf("%.17g", x)
    } else {
      kind <- "text"; v <- paste0("s", as.character(x))
    }
    v[is.na(x)] <- ""
    list(kind = kind, values = v)
  }

  write <- function(frame, path) {
    cells <- lapply(frame, cell)
    body <- do.call(cbind, lapply(cells, function(c) c$values))
    head <- rbind(names(frame), vapply(cells, function(c) c$kind, character(1)))
    utils::write.table(rbind(head, body), path, sep = ",", quote = TRUE, row.names = FALSE,
                       col.names = FALSE, qmethod = "double", fileEncoding = "UTF-8", eol = "\n")
  }

  scope <- new.env(parent = globalenv())
  inputs <- rows(file.path(folder, "inputs.csv"))
  for (i in seq_len(NROW(inputs))) {
    assign(inputs[[1]][[i]], read(file.path(folder, inputs[[2]][[i]])), envir = scope)
  }
  code <- parse(file.path(folder, "script.R"), encoding = "UTF-8")
  for (e in code) eval(e, envir = scope)
  found <- ls(scope)
  found <- found[vapply(found, function(n) is.data.frame(get(n, envir = scope)), logical(1))]
  files <- character(0)
  for (i in seq_along(found)) {
    files[[i]] <- paste0(i - 1, ".csv")
    write(get(found[[i]], envir = scope), file.path(folder, "out", files[[i]]))
  }
  utils::write.table(cbind(found, files), file.path(folder, "out", "frames.csv"), sep = ",",
                     quote = TRUE, row.names = FALSE, col.names = FALSE, qmethod = "double",
                     fileEncoding = "UTF-8", eol = "\n")
})
