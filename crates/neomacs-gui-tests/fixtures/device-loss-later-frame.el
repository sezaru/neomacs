;;; device-loss-later-frame.el --- GPU recovery without the first frame -*- lexical-binding: t -*-

(blink-cursor-mode -1)
(defvar loss-first-frame (selected-frame))
(defvar loss-submission nil)

(defun loss-submission ()
  "The number of the last frame that reached the screen."
  (let ((receipt (with-temp-buffer
                   (insert-file-contents
                    (getenv "NEOMACS_GUI_PRESENTATION_RECEIPT"))
                   (read (current-buffer)))))
    (and (eq (plist-get receipt :outcome) 'presented)
         (plist-get receipt :submission))))

(defun loss-close-first-frame ()
  (select-frame-set-input-focus (make-frame))
  (switch-to-buffer "*later frame*")
  (delete-frame loss-first-frame))

(defun loss-finish ()
  (let ((submission (loss-submission)))
    (princ (format "LATER-FRAME-%s before %S after %S\n"
                   (if (and loss-submission submission
                            (> submission loss-submission))
                       "PASS"
                     "FAIL")
                   loss-submission submission)
           #'external-debugging-output))
  (kill-emacs 0))

(run-at-time 1.5 nil #'loss-close-first-frame)
(run-at-time 3 nil #'neomacs--debug-lose-device)
(run-at-time 6 nil (lambda ()
                     (setq loss-submission (loss-submission))
                     (with-current-buffer (window-buffer)
                       (insert "text after the device was lost"))))
(run-at-time 8 nil #'loss-finish)
