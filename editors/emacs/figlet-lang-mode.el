;;; figlet-lang-mode.el --- Major mode for the Figlet language -*- lexical-binding: t -*-

;; Copyright (c) 2026 kketch
;; SPDX-License-Identifier: MIT
;; Version: 0.1.0
;; Package-Requires: ((emacs "29.1"))
;; Keywords: languages
;; URL: https://github.com/kketch/figlet

;;; Commentary:

;; Highlighting and indentation for .figlet files.  It is not related to
;; figlet.el, which draws large letters.

;;; Code:

(require 'seq)

(defconst figlet-lang--ident "[A-Za-z_][A-Za-z0-9_]*")
(defconst figlet-lang--path "[A-Za-z_][A-Za-z0-9_]*\\(?:\\.[A-Za-z_][A-Za-z0-9_]*\\)*")
(defconst figlet-lang--key "\\(?:[A-Za-z_][A-Za-z0-9_-]*\\|\"\\(?:[^\"\\]\\|\\\\.\\)*\"\\)")
(defconst figlet-lang--number "-?\\(?:0\\|[1-9][0-9]*\\)\\(?:\\.[0-9]+\\)?\\(?:[eE][+-]?[0-9]+\\)?")
(defconst figlet-lang--prim (regexp-opt '("str" "int" "num" "bool" "any" "null")))

;; Each rule is a regexp and the faces of its groups.  At each place, the first
;; one that matches is used.

(defconst figlet-lang--value-rules
  `((,(concat "\\(" figlet-lang--key "\\)\\??[ \t]*:") font-lock-property-name-face)
    ("\\(true\\|false\\|null\\)\\_>" font-lock-constant-face)
    (,(concat "\\(" figlet-lang--number "\\)\\_>") font-lock-number-face)))

(defconst figlet-lang--type-rules
  `((,(car (car figlet-lang--value-rules)) font-lock-property-name-face)
    (,(concat "\\(" figlet-lang--prim "\\)\\_>") font-lock-type-face)
    ("\\([A-Z][A-Za-z0-9_]*\\)" font-lock-type-face)
    (,(concat "\\(" figlet-lang--ident "\\)[ \t]*=") font-lock-variable-name-face)
    ,@(cdr figlet-lang--value-rules)))

(defconst figlet-lang--expr-rules
  `(("\\(as\\)[ \t]+|" font-lock-keyword-face)
    ("\\(@data\\)\\_>" font-lock-keyword-face)
    (,(concat "([ \t]*\\(" figlet-lang--ident "\\)") font-lock-function-name-face)
    ("([ \t]*\\([-=!<>+*/]+\\)\\(?:[ \t]\\|$\\)" font-lock-function-name-face)
    ,@figlet-lang--value-rules
    (,(concat "\\(" figlet-lang--path "\\)") font-lock-variable-name-face)))

(defconst figlet-lang--content-rules
  `((,(concat "\\(@[a-z]+\\)=([ \t]*\\(" figlet-lang--ident "\\)")
     font-lock-property-name-face font-lock-keyword-face)
    ("\\([A-Za-z_][A-Za-z0-9_-]*\\)=[\"{]" font-lock-property-name-face)))

(defun figlet-lang--mode (position)
  "The mode of the section that POSITION is in, and nil before the first one."
  (save-excursion
    (goto-char position)
    (end-of-line)
    (when (re-search-backward "^@mode[ \t]+\\(data\\|schema\\|plan\\|ui\\)\\_>" nil t)
      (intern (match-string-no-properties 1)))))

(defun figlet-lang--in-embedded-ui-p ()
  "Whether the current line is in the block of a `= return @ui'."
  (save-excursion
    (back-to-indentation)
    (let ((indent (current-column)) (found nil) (done nil))
      (while (and (not found) (not done) (> indent 0) (zerop (forward-line -1)))
        (back-to-indentation)
        (cond
         ((or (eolp) (>= (current-column) indent)))
         ((looking-at-p "=[ \t]*return[ \t]+@ui\\_>") (setq found t))
         ((looking-at-p "[=@]\\|\\(?:if\\|else\\|match\\)\\_>")
          ;; A condition can be in a plan or in its UI, so the search goes on
          (if (looking-at-p "[=@]") (setq done t) (setq indent (current-column))))
         (t (setq indent (current-column)))))
      found)))

(defun figlet-lang--put (group face)
  "Give FACE to what GROUP matched."
  (when (match-beginning group)
    (put-text-property (match-beginning group) (match-end group) 'face face)))

(defun figlet-lang--fontify (rules end)
  "Fontify with RULES from point to END, leaving strings and comments out."
  (while (< (point) end)
    (let* ((state (syntax-ppss))
           (rule (and (not (nth 8 state))
                      (or (bolp) (not (memq (char-syntax (char-before)) '(?w ?_))) (looking-at-p "[@(]"))
                      (seq-find (lambda (rule) (looking-at (car rule))) rules))))
      (cond
       ((nth 8 state) (figlet-lang--skip-string (nth 8 state) end))
       (rule
        (looking-at (car rule))
        (seq-do-indexed (lambda (face i) (figlet-lang--put (1+ i) face)) (cdr rule))
        (goto-char (max (1+ (point)) (match-end (1- (length rule))))))
       (t (forward-char))))))

(defun figlet-lang--skip-string (start end)
  "Go to the end of the string or comment at START, but not after END."
  (goto-char start)
  (unless (ignore-errors (forward-sexp) (> (point) start))
    (goto-char end))
  (when (eq (char-after start) ?/) (goto-char end))
  (goto-char (max (1+ start) (min (point) end))))

(defun figlet-lang--content (end)
  "Fontify what follows a tag or a component, up to END."
  (while (< (point) end)
    (cond
     ((nth 8 (syntax-ppss)) (figlet-lang--skip-string (nth 8 (syntax-ppss)) end))
     ((and (memq (char-before) '(?\s ?\t))
           (seq-some (lambda (rule)
                       (when (looking-at (car rule))
                         (seq-do-indexed (lambda (face i) (figlet-lang--put (1+ i) face)) (cdr rule))
                         (goto-char (match-end 1))
                         t))
                     figlet-lang--content-rules)))
     ;; The value of an event or an interpolation, the rest is text
     ((memq (char-after) '(?\( ?{))
      (let* ((start (point))
             (is-action (eq (char-after) ?\())
             (close (min end (condition-case nil (scan-sexps start 1) (error end)))))
        (when is-action (skip-chars-forward "( \t") (skip-chars-forward "A-Za-z0-9_"))
        (figlet-lang--fontify figlet-lang--expr-rules close)
        (goto-char (max (1+ start) close))))
     (t (forward-char)))))

(defun figlet-lang--node (end)
  "Fontify the line of UI at point, up to END."
  (cond
   ((looking-at "\\(signal\\|else[ \t]+if\\|if\\|else\\|each\\)\\_>")
    (figlet-lang--put 1 'font-lock-keyword-face)
    (goto-char (match-end 0))
    (figlet-lang--fontify `(("\\(else\\)\\_>" font-lock-keyword-face) ,@figlet-lang--expr-rules) end))
   ((looking-at "\\([A-Z][A-Za-z0-9_]*\\)")
    (figlet-lang--put 1 'font-lock-type-face)
    (goto-char (match-end 0))
    (figlet-lang--content end))
   ((looking-at "\\([a-z][A-Za-z0-9_-]*\\)\\(\\(?:\\.[A-Za-z0-9_-]+\\)*\\)")
    (figlet-lang--put 1 'font-lock-builtin-face)
    (figlet-lang--put 2 'font-lock-constant-face)
    (goto-char (match-end 0))
    (figlet-lang--content end))))

(defun figlet-lang--statement (end)
  "Fontify the line of a plan at point, up to END."
  (cond
   ((looking-at (concat "\\(=\\)[ \t]*\\(let\\)[ \t]*([ \t]*\\(" figlet-lang--path "\\)"))
    (figlet-lang--put 3 'font-lock-function-name-face))
   ((looking-at "\\(=\\)[ \t]*\\(return\\)[ \t]+\\(@ui\\)\\_>[ \t]*")
    (figlet-lang--put 3 'font-lock-keyword-face))
   ((looking-at "\\(=\\)[ \t]*\\(each\\|parallel\\|await_approval\\|return\\)\\_>"))
   ((looking-at (concat "\\(=\\)[ \t]*\\(?2:\\)\\(?3:" figlet-lang--path "\\)"))
    (figlet-lang--put 3 'font-lock-function-name-face))
   ((looking-at "\\(let\\|else[ \t]+if\\|if\\|else\\|match\\)\\_>"))
   ;; The patterns of a match
   ((looking-at (concat "\\(?:\"\\|\\(?:" figlet-lang--prim "\\)\\_>\\)"))
    (figlet-lang--fontify figlet-lang--type-rules end)
    (set-match-data (list (point) (point))))
   (t (set-match-data (list (point) (point)))))
  (figlet-lang--put 1 'font-lock-keyword-face)
  (figlet-lang--put 2 'font-lock-keyword-face)
  (let ((is-ui (and (match-beginning 3) (equal (match-string 3) "@ui"))))
    (goto-char (match-end 0))
    (if is-ui (figlet-lang--node end) (figlet-lang--fontify figlet-lang--expr-rules end))))

(defun figlet-lang--line ()
  "Fontify the current line."
  (let ((end (line-end-position))
        (mode (figlet-lang--mode (point)))
        (depth (car (syntax-ppss (line-beginning-position)))))
    (goto-char (line-beginning-position))
    (skip-chars-forward " \t")
    (cond
     ((nth 8 (syntax-ppss)))
     ((looking-at (concat "\\(@mode\\)[ \t]+\\([a-z]+\\)\\(?:[ \t]+\\(" figlet-lang--ident "\\)\\)?"))
      (figlet-lang--put 1 'font-lock-keyword-face)
      (figlet-lang--put 2 'font-lock-type-face)
      (figlet-lang--put 3 'font-lock-function-name-face))
     ((looking-at "\\(@\\(?:input\\|output\\|props\\)\\)\\_>")
      (figlet-lang--put 1 'font-lock-keyword-face)
      (goto-char (match-end 0))
      (figlet-lang--fontify figlet-lang--type-rules end))
     ((eq mode 'data) (figlet-lang--fontify figlet-lang--value-rules end))
     ((eq mode 'schema)
      (when (and (zerop depth) (looking-at "\\(type\\)[ \t]"))
        (figlet-lang--put 1 'font-lock-keyword-face)
        (goto-char (match-end 0)))
      (figlet-lang--fontify figlet-lang--type-rules end))
     ;; The rest of an expression that started on a line above
     ((> depth 0)
      (let ((close (save-excursion
                     (condition-case nil (progn (up-list depth) (point)) (error end)))))
        (figlet-lang--fontify figlet-lang--expr-rules (min close end))
        (when (< (point) end)
          (if (or (eq mode 'ui) (figlet-lang--in-embedded-ui-p))
              (figlet-lang--content end)
            (figlet-lang--fontify figlet-lang--expr-rules end)))))
     ((or (eq mode 'ui) (figlet-lang--in-embedded-ui-p)) (figlet-lang--node end))
     ((eq mode 'plan) (figlet-lang--statement end)))))

(defun figlet-lang--matcher (limit)
  "Fontify the lines from point to LIMIT.  Always returns nil."
  (beginning-of-line)
  (while (and (< (point) limit) (not (eobp)))
    (save-excursion (save-match-data (figlet-lang--line)))
    (forward-line))
  nil)

(defun figlet-lang--interpolation (limit)
  "Find the next `{expr}' in a string, before LIMIT."
  (let ((found nil))
    (while (and (not found) (re-search-forward "{\\([^{}\"\n]*\\)}" limit t))
      (let ((start (match-beginning 0)))
        (setq found (save-match-data
                      (and (nth 3 (save-excursion (syntax-ppss start)))
                           (not (eq (char-before start) ?\\))
                           (memq (figlet-lang--mode start) '(plan ui)))))))
    found))

(defun figlet-lang--escape (limit)
  "Find the next escape sequence in a string, before LIMIT."
  (let ((found nil))
    (while (and (not found) (re-search-forward "\\\\\\(?:u[0-9A-Fa-f]\\{4\\}\\|.\\)" limit t))
      (let ((start (match-beginning 0)))
        (setq found (save-match-data (nth 3 (save-excursion (syntax-ppss start)))))))
    found))

(defun figlet-lang--propertize (start end)
  "Between START and END, `//' in the middle of a word is not a comment."
  (goto-char start)
  (while (re-search-forward "[^ \t\n]\\(//+\\)" end t)
    (put-text-property (match-beginning 1) (match-end 1) 'syntax-table (string-to-syntax "."))))

(defvar figlet-lang-font-lock-keywords
  '(figlet-lang--matcher
    (figlet-lang--escape 0 'font-lock-escape-face t)
    (figlet-lang--interpolation 1 'font-lock-variable-name-face t)))

(defvar figlet-lang-mode-syntax-table
  (let ((table (make-syntax-table)))
    (modify-syntax-entry ?/ ". 12" table)
    (modify-syntax-entry ?\n ">" table)
    (modify-syntax-entry ?\" "\"" table)
    (modify-syntax-entry ?\\ "\\" table)
    (modify-syntax-entry ?_ "_" table)
    (modify-syntax-entry ?- "_" table)
    (dolist (char '(?= ?| ?@ ?. ?? ?% ?' ?< ?> ?& ?* ?+))
      (modify-syntax-entry char "." table))
    table))

(defun figlet-lang-indent-line ()
  "Indent like the line above, one level deeper when that one needs a block.
Called again, go back to the left one level at a time."
  (interactive)
  (let* ((current (current-indentation))
         (base (save-excursion
                 (beginning-of-line)
                 (if (not (re-search-backward "^[ \t]*[^ \t\n]" nil t))
                     0
                   (+ (current-indentation)
                      (if (looking-at-p
                           (concat "[ \t]*\\(?:=[ \t]*\\(?:each\\|parallel\\)\\_>.*"
                                   "\\|=[ \t]*return[ \t]+@ui[ \t]*"
                                   "\\|\\(?:if\\|else\\|match\\|each\\)\\_>[^\"\n]*"
                                   "\\|.*[{[(][ \t]*\\|[A-Za-z_][A-Za-z0-9_-]*:[ \t]*\\)$"))
                          2 0)))))
         (base (if (save-excursion (back-to-indentation) (looking-at-p "[])}]")) (max 0 (- base 2)) base))
         (target (if (and (eq last-command this-command) (> current 0)) (- current 2) base)))
    (if (<= (current-column) current)
        (indent-line-to (max 0 target))
      (save-excursion (indent-line-to (max 0 target))))))

;;;###autoload
(define-derived-mode figlet-lang-mode prog-mode "Figlet"
  "Major mode for the Figlet language."
  (setq-local comment-start "// ")
  (setq-local comment-start-skip "//+[ \t]*")
  (setq-local comment-end "")
  (setq-local indent-tabs-mode nil)
  (setq-local tab-width 2)
  (setq-local electric-indent-inhibit t)
  (setq-local indent-line-function #'figlet-lang-indent-line)
  (setq-local syntax-propertize-function #'figlet-lang--propertize)
  (setq-local font-lock-defaults
              '(figlet-lang-font-lock-keywords)))

;;;###autoload
(add-to-list 'auto-mode-alist '("\\.figlet\\'" . figlet-lang-mode))

(provide 'figlet-lang-mode)
;;; figlet-lang-mode.el ends here
