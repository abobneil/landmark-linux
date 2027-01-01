"""The limits that Headland has to keep. This is the only place for them.

They are the owner's decisions. Nobody raises one to make a test pass.
"""

# From a key press to the first sound of its words, in the shell itself: the delay that the KVM and
# the recording add is measured and taken off. The 95th percentile counts.
KEY_TO_SOUND = 0.050
KEY_TO_SOUND_PRESSES = 20  # fewer say nothing about the 95th percentile

# From the start of the kernel to the first spoken word. Not decided yet: only reported.
BOOT_TO_SPEECH = None
