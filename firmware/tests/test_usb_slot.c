#include "usb_i2c.h"
#include "usbd_core.h"
#include "bridge_protocol.h"
#include "multibus.h"
#include "multibus_fake.h"
#include <assert.h>
#include <stdio.h>
#include <string.h>
const struct usb_descriptor usb_i2c_descriptor={0};
static void (*event_handler)(uint8_t,uint8_t);
static struct usbd_endpoint *in_ep,*out_ep;
static uint8_t *rx;
static unsigned reads,writes,aborts,commits;
static bool ready=true,reset_in_command,fail_write;
static bool out_armed, in_pending, link_suspended;
static bool suspend_on_speed_read;
static uint8_t last_reply[8];
void usb_i2c_fill_serial(void) {}
void usbd_desc_register(uint8_t b,const struct usb_descriptor *d){(void)b;(void)d;}
void usbd_add_interface(uint8_t b,struct usbd_interface *i){(void)b;(void)i;}
void usbd_add_endpoint(uint8_t b,struct usbd_endpoint *e){(void)b;if(e->ep_addr==USB_I2C_EP_IN)in_ep=e;else out_ep=e;}
void usbd_initialize(uint8_t b,uint32_t reg,void (*handler)(uint8_t,uint8_t)){(void)b;(void)reg;event_handler=handler;}
int usbd_ep_start_read(uint8_t b,uint8_t ep,uint8_t *data,uint32_t n)
{(void)b;assert(ep==USB_I2C_EP_OUT && n==4608 && !out_armed && !link_suspended);out_armed=true;rx=data;++reads;return 0;}
int usbd_ep_start_write(uint8_t b,uint8_t ep,const uint8_t *data,uint32_t n)
{
    (void)b;
    assert(ep == USB_I2C_EP_IN && n == sizeof(last_reply) && !in_pending && !link_suspended);
    memcpy(last_reply, data, n);
    ++writes;
    in_pending = !fail_write;
    return fail_write ? -1 : 0;
}
void bridge_ports_abort(void){++aborts;}
void bridge_ports_poll(void){}
void i2c_int_abort(void){}
void i2c_int_poll(void){}
void io_abort(void){}
void io_poll(void){}
static void usb_event(uint8_t event)
{
    if (event == USBD_EVENT_SUSPEND) {
        link_suspended = true;
    } else {
        link_suspended = false;
        if (event != USBD_EVENT_RESUME) {
            out_armed = false;
            in_pending = false;
        }
    }
    event_handler(0, event);
}
uint8_t usbd_get_port_speed(uint8_t b)
{
    (void)b;
    if (suspend_on_speed_read) {
        suspend_on_speed_read = false;
        usb_event(USBD_EVENT_SUSPEND);
    }
    return USB_SPEED_HIGH;
}
void bridge_protocol_start(bridge_protocol_t *p,const uint8_t *req,uint32_t n,uint16_t mps,uint8_t *rsp)
{
    assert(n==8 && mps==512);memset(p,0,sizeof(*p));memcpy(rsp,req,8);p->response=rsp;p->response_len=8;
    p->command = req[0];
    ++commits;
    if(reset_in_command)usb_event(USBD_EVENT_RESET);
}
bool bridge_protocol_poll(bridge_protocol_t *p)
{
    (void)p;
    return ready;
}
static bool deliver_out(uint8_t cmd, uint8_t seq)
{
    if (!out_armed) return false;
    out_armed = false;
    assert(rx);
    memset(rx, 0, 8);
    rx[0] = cmd;
    rx[1] = seq;
    out_ep->ep_cb(0, USB_I2C_EP_OUT, 8);
    return true;
}
static void receive(void)
{assert(deliver_out(1,0));usb_i2c_task();assert(last_reply[0]==1 || !ready || reset_in_command);}
static void complete_in(void)
{
    in_pending = false;
    in_ep->ep_cb(0, USB_I2C_EP_IN, 8);
}
static void finish_in(void)
{
    complete_in();
    usb_i2c_task();
}

static void test_suspend_keeps_endpoint_ownership(void)
{
    const unsigned first_read = reads;
    const unsigned first_write = writes;
    usb_event(USBD_EVENT_SUSPEND);
    usb_event(USBD_EVENT_RESUME);
    /* A fresh PING can complete on the still-primed OUT before the task runs. */
    assert(deliver_out(1, 0xB1));
    usb_i2c_task();
    assert(reads == first_read && writes == first_write + 1 && last_reply[1] == 0xB1);
    finish_in();

    usb_event(USBD_EVENT_SUSPEND);
    /* A completion delivered during suspend releases the old OUT and is dropped. */
    const unsigned before_drop = commits;
    assert(deliver_out(1, 0xB2));
    usb_i2c_task();
    assert(commits == before_drop && !out_armed && reads == first_read + 1);
    usb_event(USBD_EVENT_RESUME);
    usb_i2c_task();
    assert(commits == before_drop && out_armed && reads == first_read + 2);
}

static void test_suspend_between_out_and_request_start(void)
{
    const uint8_t recovery_events[] = {
        USBD_EVENT_RESUME, USBD_EVENT_DISCONNECTED, USBD_EVENT_RESET
    };
    for (unsigned i = 0; i < sizeof(recovery_events); ++i) {
        const unsigned first_write = writes;
        const unsigned first_commit = commits;
        assert(deliver_out(1, 0x71));
        usb_i2c_task();
        assert(in_pending && writes == first_write + 1 && last_reply[1] == 0x71);
        assert(commits == first_commit + 1);
        finish_in();

        assert(deliver_out(1, 0x72));
        /* Inject SUSPEND after consuming the OUT, before validating its session. */
        suspend_on_speed_read = true;
        usb_i2c_task();
        assert(!suspend_on_speed_read && link_suspended);
        assert(!in_pending && writes == first_write + 1 && commits == first_commit + 1);

        usb_event(recovery_events[i]);
        if (recovery_events[i] != USBD_EVENT_RESUME) usb_event(USBD_EVENT_CONFIGURED);
        usb_i2c_task();
        assert(writes == first_write + 1 && commits == first_commit + 1);
        assert(out_armed && !in_pending);

        assert(deliver_out(1, 0x73));
        usb_i2c_task();
        assert(in_pending && writes == first_write + 2 && commits == first_commit + 2);
        assert(last_reply[0] == 1 && last_reply[1] == 0x73);
        finish_in();
    }
}

int main(void)
{
    mb_init();
    usb_i2c_init(0,0);usb_event(USBD_EVENT_CONFIGURED);usb_i2c_task();assert(reads==1);
    receive();assert(writes==1 && reads==1 && commits==1);
    usb_i2c_task();assert(reads==1 && writes==1);
    finish_in();assert(reads==2 && writes==1);
    /* An unsolicited stale callback while no IN is active cannot release the
     * next request's reply slot. */
    in_ep->ep_cb(0,USB_I2C_EP_IN,8);receive();usb_i2c_task();assert(writes==2 && reads==2);
    /* USB epoch cleanup owns every new output, not just the I2C port. */
    mb_fake_pwm=true;mb_fake_capture=true;mb_fake_cs=true;
    usb_event(USBD_EVENT_DISCONNECTED);in_ep->ep_cb(0,USB_I2C_EP_IN,8);usb_i2c_task();assert(reads==2);
    assert(!mb_fake_pwm && !mb_fake_capture && !mb_fake_cs);
    usb_event(USBD_EVENT_RESET);usb_event(USBD_EVENT_CONFIGURED);usb_i2c_task();assert(reads==3);
    receive();usb_i2c_task();assert(writes==3 && reads==3);
    finish_in();assert(reads==4);
    /* Reset after a side effect completed suppresses its old response; it
     * never replays the operation and does not undo the side effect. */
    reset_in_command=true;receive();assert(commits==4 && writes==3);
    usb_i2c_task();assert(commits==4 && writes==3);
    reset_in_command=false;usb_event(USBD_EVENT_CONFIGURED);usb_i2c_task();assert(reads==5);
    ready=false;receive();assert(commits==5 && writes==3);
    usb_event(USBD_EVENT_RESET);usb_i2c_task();ready=true;usb_i2c_task();assert(writes==3);
    usb_event(USBD_EVENT_CONFIGURED);usb_i2c_task();fail_write=true;receive();assert(writes==4 && commits==6);
    usb_i2c_task();usb_i2c_task();assert(writes==4 && commits==6 && aborts>=5);
    fail_write = false;
    usb_event(USBD_EVENT_CONFIGURED);
    usb_i2c_task();
    test_suspend_keeps_endpoint_ownership();
    test_suspend_between_out_and_request_start();
    puts("PASS USB slot: epoch reset and suspend/resume");
}
